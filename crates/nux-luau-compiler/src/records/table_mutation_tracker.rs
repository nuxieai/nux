use nux_luau_ast::arena::{AstArena, ExprId, LocalId};
use nux_luau_ast::records::ast_expr::{AstExprKind, AstExprNode};
use nux_luau_ast::records::ast_expr_binary::AstExprBinary;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_stat::AstStatNode;
use nux_luau_ast::records::ast_stat_assign::AstStatAssign;
use nux_luau_ast::records::ast_stat_compound_assign::AstStatCompoundAssign;
use nux_luau_ast::records::ast_stat_for_in::AstStatForIn;
use nux_luau_ast::records::ast_stat_function::AstStatFunction;
use nux_luau_ast::records::ast_stat_local::AstStatLocal;
use nux_luau_ast::records::ast_stat_return::AstStatReturn;
use nux_luau_ast::records::ast_visitor::AstVisitor;

use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

use crate::records::variable::Variable;

#[derive(Debug)]
pub struct TableMutationTracker<'a> {
    pub(crate) arena: &'a AstArena,
    pub(crate) variables: &'a DenseHashMap<LocalId, Variable>,
    pub(crate) escaped: DenseHashSet<LocalId>,
}

impl<'a> TableMutationTracker<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn table_mutation_tracker(
        arena: &'a AstArena,
        variables: &'a DenseHashMap<LocalId, Variable>,
    ) -> Self {
        Self {
            arena,
            variables,
            escaped: DenseHashSet::new(LocalId::NONE),
        }
    }

    pub fn mark_escaped(&mut self, mut expr: ExprId) {
        loop {
            let Some(node) = self.arena.expr(expr) else {
                return;
            };
            match node.kind {
                AstExprKind::Local(local) => {
                    self.escaped.insert(local.local);
                    return;
                }
                AstExprKind::Group(group) => {
                    expr = group.expr;
                }
                AstExprKind::TypeAssertion(assertion) => {
                    expr = assertion.expr;
                }
                AstExprKind::Instantiate(inst) => {
                    expr = inst.expr;
                }
                AstExprKind::IfElse(if_else) => {
                    self.mark_escaped(if_else.true_expr);
                    expr = if_else.false_expr;
                }
                AstExprKind::Binary(bin)
                    if bin.op == AstExprBinary::And || bin.op == AstExprBinary::Or =>
                {
                    self.mark_escaped(bin.left);
                    expr = bin.right;
                }
                _ => return,
            }
        }
    }

    pub fn mark_escaped_table_index(&mut self, expr: ExprId, is_lvalue: bool) {
        let Some(node) = self.arena.expr(expr) else {
            return;
        };
        match node.kind {
            AstExprKind::IndexName(idx_id) => {
                if let Some(idx_name) = self.arena.expr_index_name(idx_id) {
                    self.mark_escaped(idx_name.expr);
                }
            }
            AstExprKind::IndexExpr(idx_expr) => {
                self.mark_escaped(idx_expr.expr);
                if is_lvalue {
                    self.mark_escaped(idx_expr.index);
                }
            }
            _ => {}
        }
    }
}

impl<'a> AstVisitor for TableMutationTracker<'a> {
    fn visit_expr_call(&mut self, _id: ExprId, _node: &AstExprNode, node: &AstExprCall) -> bool {
        for &arg in self.arena.exprs(node.args) {
            self.mark_escaped(arg);
        }

        if node.self_ {
            self.mark_escaped_table_index(node.func, false);
        }

        true
    }

    fn visit_expr_table(&mut self, _id: ExprId, _node: &AstExprNode, node: &AstExprTable) -> bool {
        for item in self.arena.table_items(node.items) {
            if item.key.is_some() {
                self.mark_escaped(item.key);
            }
            self.mark_escaped(item.value);
        }
        true
    }

    fn visit_stat_local(&mut self, _node: &AstStatNode, node: &AstStatLocal) -> bool {
        for &value in self.arena.exprs(node.values).iter().take(node.vars.len()) {
            self.mark_escaped(value);
        }
        true
    }

    fn visit_stat_assign(&mut self, _node: &AstStatNode, node: &AstStatAssign) -> bool {
        for &rhs in self.arena.exprs(node.values) {
            self.mark_escaped(rhs);
        }
        for &lhs in self.arena.exprs(node.vars) {
            self.mark_escaped_table_index(lhs, true);
        }
        true
    }

    fn visit_stat_compound_assign(
        &mut self,
        _node: &AstStatNode,
        node: &AstStatCompoundAssign,
    ) -> bool {
        self.mark_escaped_table_index(node.var, true);
        true
    }

    fn visit_stat_function(&mut self, _node: &AstStatNode, node: &AstStatFunction) -> bool {
        self.mark_escaped_table_index(node.name, true);
        true
    }

    fn visit_stat_for_in(&mut self, _node: &AstStatNode, node: &AstStatForIn) -> bool {
        for &expr in self.arena.exprs(node.values) {
            self.mark_escaped(expr);
        }
        true
    }

    fn visit_stat_return(&mut self, _node: &AstStatNode, node: &AstStatReturn) -> bool {
        for &expr in self.arena.exprs(node.list) {
            self.mark_escaped(expr);
        }
        true
    }
}
