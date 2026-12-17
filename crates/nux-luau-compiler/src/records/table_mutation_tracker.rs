use nux_luau_ast::records::ast_expr::AstExpr;
use nux_luau_ast::records::ast_expr_binary::AstExprBinary;
use nux_luau_ast::records::ast_expr_call::AstExprCall;
use nux_luau_ast::records::ast_expr_group::AstExprGroup;
use nux_luau_ast::records::ast_expr_if_else::AstExprIfElse;
use nux_luau_ast::records::ast_expr_index_expr::AstExprIndexExpr;
use nux_luau_ast::records::ast_expr_index_name::AstExprIndexName;
use nux_luau_ast::records::ast_expr_instantiate::AstExprInstantiate;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_expr_table::AstExprTable;
use nux_luau_ast::records::ast_expr_type_assertion::AstExprTypeAssertion;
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
use nux_luau_ast::arena::LocalId;

#[derive(Debug)]
pub struct TableMutationTracker<'a> {
    pub(crate) variables: &'a DenseHashMap<LocalId, Variable>,
    pub(crate) escaped: DenseHashSet<LocalId>,
}

impl<'a> TableMutationTracker<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn table_mutation_tracker(variables: &'a DenseHashMap<LocalId, Variable>) -> Self {
        Self {
            variables,
            escaped: DenseHashSet::new(LocalId::NONE),
        }
    }

    pub fn mark_escaped(&mut self, mut expr: *mut AstExpr) {
        loop {
            if expr.is_null() {
                return;
            }
            unsafe {
                let node_ptr = expr as *mut nux_luau_ast::records::ast_node::AstNode;

                let local = nux_luau_ast::rtti::ast_node_as::<AstExprLocal>(node_ptr);
                if !local.is_null() {
                    self.escaped.insert((*local).local);
                    return;
                }

                let group = nux_luau_ast::rtti::ast_node_as::<AstExprGroup>(node_ptr);
                if !group.is_null() {
                    expr = (*group).expr;
                    continue;
                }

                let assertion = nux_luau_ast::rtti::ast_node_as::<AstExprTypeAssertion>(node_ptr);
                if !assertion.is_null() {
                    expr = (*assertion).expr;
                    continue;
                }

                let inst = nux_luau_ast::rtti::ast_node_as::<AstExprInstantiate>(node_ptr);
                if !inst.is_null() {
                    expr = (*inst).expr;
                    continue;
                }

                let if_else = nux_luau_ast::rtti::ast_node_as::<AstExprIfElse>(node_ptr);
                if !if_else.is_null() {
                    self.mark_escaped((*if_else).true_expr);
                    expr = (*if_else).false_expr;
                    continue;
                }

                let bin = nux_luau_ast::rtti::ast_node_as::<AstExprBinary>(node_ptr);
                if !bin.is_null() {
                    if (*bin).op == AstExprBinary::And || (*bin).op == AstExprBinary::Or {
                        self.mark_escaped((*bin).left);
                        expr = (*bin).right;
                        continue;
                    } else {
                        return;
                    }
                }

                return;
            }
        }
    }

    pub fn mark_escaped_table_index(&mut self, expr: *mut AstExpr, is_lvalue: bool) {
        if expr.is_null() {
            return;
        }
        unsafe {
            let node_ptr = expr as *mut nux_luau_ast::records::ast_node::AstNode;

            let idx_name = nux_luau_ast::rtti::ast_node_as::<AstExprIndexName>(node_ptr);
            if !idx_name.is_null() {
                self.mark_escaped((*idx_name).expr);
                return;
            }

            let idx_expr = nux_luau_ast::rtti::ast_node_as::<AstExprIndexExpr>(node_ptr);
            if !idx_expr.is_null() {
                self.mark_escaped((*idx_expr).expr);
                if is_lvalue {
                    self.mark_escaped((*idx_expr).index);
                }
            }
        }
    }
}

impl<'a> AstVisitor for TableMutationTracker<'a> {
    fn visit_expr_call(&mut self, node: &AstExprCall) -> bool {
        for &arg in node.args.as_slice() {
            self.mark_escaped(arg);
        }

        if node.self_ {
            self.mark_escaped_table_index(node.func, false);
        }

        true
    }

    fn visit_expr_table(&mut self, node: &AstExprTable) -> bool {
        for item in node.items.as_slice() {
            if !item.key.is_null() {
                self.mark_escaped(item.key);
            }
            self.mark_escaped(item.value);
        }
        true
    }

    fn visit_stat_local(&mut self, _node: &AstStatNode, node: &AstStatLocal) -> bool {
        for &value in node.values.as_slice().iter().take(node.vars.len()) {
            self.mark_escaped(value);
        }
        true
    }

    fn visit_stat_assign(&mut self, _node: &AstStatNode, node: &AstStatAssign) -> bool {
        for &rhs in node.values.as_slice() {
            self.mark_escaped(rhs);
        }
        for &lhs in node.vars.as_slice() {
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
        for &expr in node.values.as_slice() {
            self.mark_escaped(expr);
        }
        true
    }

    fn visit_stat_return(&mut self, _node: &AstStatNode, node: &AstStatReturn) -> bool {
        for &expr in node.list.as_slice() {
            self.mark_escaped(expr);
        }
        true
    }
}
