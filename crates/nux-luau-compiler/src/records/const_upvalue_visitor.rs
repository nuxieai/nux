use crate::records::compiler::Compiler;
use alloc::vec::Vec;
use nux_luau_ast::arena::{ExprId, FuncId, LocalId};
use nux_luau_ast::records::ast_expr::AstExprNode;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_visitor::AstVisitor;

#[derive(Debug, Clone)]
pub struct ConstUpvalueVisitor<'b, 'a, 'enc> {
    pub(crate) self_: &'b Compiler<'a, 'enc>,
    pub(crate) upvals: Vec<LocalId>,
}

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn const_upvalue_visitor_const_upvalue_visitor(&self) -> ConstUpvalueVisitor<'_, 'a, 'enc> {
        ConstUpvalueVisitor {
            self_: self,
            upvals: Vec::new(),
        }
    }
}

impl ConstUpvalueVisitor<'_, '_, '_> {
    pub fn visit_ast_expr_local(&mut self, id: ExprId, node: &AstExprLocal) -> bool {
        if node.upvalue && self.self_.is_constant(id) {
            self.upvals.push(node.local);
        }
        false
    }
}

impl AstVisitor for ConstUpvalueVisitor<'_, '_, '_> {
    fn visit_expr_local(&mut self, id: ExprId, _node: &AstExprNode, expr: &AstExprLocal) -> bool {
        self.visit_ast_expr_local(id, expr)
    }

    fn visit_expr_function(
        &mut self,
        _id: ExprId,
        _func_id: FuncId,
        _node: &AstExprNode,
        _func: &AstExprFunction,
    ) -> bool {
        false
    }
}
