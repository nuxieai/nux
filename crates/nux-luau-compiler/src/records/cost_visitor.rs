//! Source: `Compiler/src/CostModel.cpp:103-419`

use crate::enums::type_constant_folding::Type;
use crate::functions::always_terminates::always_terminates;
use crate::functions::get_trip_count::get_trip_count;
use crate::functions::is_constant_false::is_constant_false;
use crate::functions::is_constant_true::is_constant_true;
use crate::records::constant::Constant;
use crate::records::cost::Cost;
use nux_luau_ast::arena::{AstArena, BlockId, ExprId, LocalId};
use nux_luau_ast::records::ast_expr::{AstExprKind, AstExprNode};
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
use nux_luau_ast::visit::{ast_stat_block_visit, ast_stat_visit};
use nux_luau_common::records::dense_hash_map::DenseHashMap;

#[derive(Debug)]
pub struct CostVisitor<'a> {
    pub(crate) arena: &'a AstArena,
    pub(crate) builtins: &'a DenseHashMap<ExprId, i32>,
    pub(crate) constants: &'a DenseHashMap<ExprId, Constant>,
    pub(crate) vars: DenseHashMap<LocalId, u64>,
    pub(crate) result: Cost,
}

impl<'a> CostVisitor<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn cost_visitor(
        arena: &'a AstArena,
        builtins: &'a DenseHashMap<ExprId, i32>,
        constants: &'a DenseHashMap<ExprId, Constant>,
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
    pub(crate) fn assign(&mut self, expr: ExprId) {
        let Some(AstExprKind::Local(expr_local)) = self.arena.expr(expr).map(|n| n.kind) else {
            return;
        };

        if expr_local.local.is_none() {
            return;
        }

        if let Some(found) = self.vars.find_mut(&expr_local.local) {
            *found = 0;
        }
    }

    pub fn get_number(&self, node: ExprId, result: &mut f64) -> bool {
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

    fn model_node(&mut self, id: ExprId, node: AstExprNode) -> Cost {
        if id.is_some() && self.constants.find(&id).is_some() {
            return Cost::new(0, Cost::kLiteral);
        }

        match node.kind {
            AstExprKind::Group(expr) => self.model(expr.expr),
            AstExprKind::ConstantNil(_)
            | AstExprKind::ConstantBool(_)
            | AstExprKind::ConstantNumber(_)
            | AstExprKind::ConstantString(_)
            | AstExprKind::ConstantInteger(_) => Cost::new(0, Cost::kLiteral),
            AstExprKind::Local(expr) => {
                let constant = self.vars.find(&expr.local).copied().unwrap_or(0);
                Cost::new(0, constant)
            }
            AstExprKind::Global(_) => Cost::new(1, 0),
            AstExprKind::Varargs(_) => Cost::new(3, 0),
            AstExprKind::Call(call_id) => {
                let Some(expr) = self.arena.expr_call(call_id) else {
                    return Cost::default();
                };
                let bfid = self.builtins.find(&id);
                let builtin = bfid.copied().unwrap_or(0)
                    != nux_luau_common::enums::luau_builtin_function::LuauBuiltinFunction::LBF_NONE
                        as i32;
                let builtin_short = builtin && expr.args.len() <= 3;

                let mut cost = Cost::new(if builtin { 2 } else { 3 }, 0);

                if !builtin {
                    cost = cost.add(&self.model(expr.func));
                }

                for &arg in self.arena.exprs(expr.args) {
                    let ac = self.model(arg);
                    let arg_cost = if ac.model == 0 && !builtin_short {
                        Cost::new(1, 0)
                    } else {
                        ac
                    };
                    cost = cost.add(&arg_cost);
                }

                cost
            }
            AstExprKind::IndexName(idx_id) => {
                let Some(expr) = self.arena.expr_index_name(idx_id) else {
                    return Cost::default();
                };
                self.model(expr.expr).add(&Cost::new(1, 0))
            }
            AstExprKind::IndexExpr(expr) => self
                .model(expr.expr)
                .add(&self.model(expr.index))
                .add(&Cost::new(1, 0)),
            AstExprKind::Function(_) => Cost::new(10, 0),
            AstExprKind::Table(expr) => {
                let mut cost = Cost::new(10, 0);

                for item in self.arena.table_items(expr.items) {
                    if item.key.is_some() {
                        cost = cost.add(&self.model(item.key));
                    }

                    cost = cost.add(&self.model(item.value));
                    cost = cost.add(&Cost::new(1, 0));
                }

                cost
            }
            AstExprKind::Unary(expr) => {
                Cost::fold(&self.model(expr.expr), &Cost::new(0, Cost::kLiteral))
            }
            AstExprKind::Binary(expr) => {
                Cost::fold(&self.model(expr.left), &self.model(expr.right))
            }
            AstExprKind::TypeAssertion(expr) => self.model(expr.expr),
            AstExprKind::IfElse(expr) => self
                .model(expr.condition)
                .add(&self.model(expr.true_expr))
                .add(&self.model(expr.false_expr))
                .add(&Cost::new(2, 0)),
            AstExprKind::InterpString(expr) => {
                let mut cost = Cost::new(3, 0);
                for &inner_expression in self.arena.exprs(expr.expressions) {
                    cost = cost.add(&self.model(inner_expression));
                }
                cost
            }
            AstExprKind::Instantiate(expr) => self.model(expr.expr),
            AstExprKind::Error(_) => {
                nux_luau_common::LUAU_ASSERT!(false, "Unknown expression type");
                Cost::default()
            }
        }
    }

    pub fn model(&mut self, node: ExprId) -> Cost {
        let Some(&expr_node) = self.arena.expr(node) else {
            return Cost::default();
        };
        self.model_node(node, expr_node)
    }

    pub fn visit_ast_expr(&mut self, id: ExprId, node: &AstExprNode) -> bool {
        let cost = self.model_node(id, *node);
        // C++ `result += model(node)` — saturating add that zeroes the constant mask.
        self.result.add_assign(&cost);

        false
    }

    pub fn visit_ast_stat_for(&mut self, stat_for: &AstStatFor) -> bool {
        let c_from = self.model(stat_for.from);
        self.result.add_assign(&c_from);

        let c_to = self.model(stat_for.to);
        self.result.add_assign(&c_to);

        if stat_for.step.is_some() {
            let c_step = self.model(stat_for.step);
            self.result.add_assign(&c_step);
        }

        let mut trip_count = -1;
        let mut from_val = 0.0;
        let mut to_val = 0.0;
        let mut step_val = 1.0;

        if self.get_number(stat_for.from, &mut from_val)
            && self.get_number(stat_for.to, &mut to_val)
            && (stat_for.step.is_none() || self.get_number(stat_for.step, &mut step_val))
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
        for &expr_id in self.arena.exprs(node.values) {
            let cost = self.model(expr_id);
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
        self.loop_item(node.body, condition, 3);

        false
    }

    pub fn visit_ast_stat_repeat(&mut self, node: &AstStatRepeat) -> bool {
        let condition = self.model(node.condition);
        self.loop_item(node.body, condition, 3);

        false
    }

    pub fn visit_ast_stat_if(&mut self, node: &AstStatIf) -> bool {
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

        let else_is_if = matches!(
            self.arena.stat(node.elsebody).map(|n| n.kind),
            Some(AstStatKind::If(_))
        );

        let discount = if node.elsebody.is_some() && !else_is_if {
            1
        } else {
            0
        };
        self.result
            .add_assign(&Cost::new(1i32.saturating_add(discount), 0));

        true
    }

    pub fn visit_ast_stat_local(&mut self, node: &AstStatLocal) -> bool {
        let vars = self.arena.locals(node.vars);
        for (i, &expr_id) in self.arena.exprs(node.values).iter().enumerate() {
            let arg = self.model(expr_id);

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
        let vars = self.arena.exprs(node.vars);
        let values = self.arena.exprs(node.values);

        for &var_id in vars {
            self.assign(var_id);
        }

        let count = vars.len().max(values.len());
        for i in 0..count {
            let mut ac = Cost::default();
            if let Some(&var_id) = vars.get(i) {
                ac = ac.add(&self.model(var_id));
            }
            if let Some(&val_id) = values.get(i) {
                ac = ac.add(&self.model(val_id));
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
        self.assign(node.var);

        // if lhs is not a local, setting it requires an extra table operation
        let is_local = matches!(
            self.arena.expr(node.var).map(|n| n.kind),
            Some(AstExprKind::Local(_))
        );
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

            if always_terminates(arena, self.constants, stat) {
                break;
            }
        }

        false
    }
}

impl AstVisitor for CostVisitor<'_> {
    fn visit_expr(&mut self, id: ExprId, node: &AstExprNode) -> bool {
        self.visit_ast_expr(id, node)
    }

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
