use crate::records::compiler::Compiler;
use nux_luau_ast::arena::{ExprId, FuncId, LocalId};
use nux_luau_ast::records::ast_expr::AstExprNode;
use nux_luau_ast::records::ast_expr_function::AstExprFunction;
use nux_luau_ast::records::ast_expr_local::AstExprLocal;
use nux_luau_ast::records::ast_visitor::AstVisitor;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::dense_hash_set::DenseHashSet;

#[derive(Debug, Clone)]
pub struct UndefinedLocalVisitor<'b, 'a, 'enc> {
    pub(crate) self_: &'b Compiler<'a, 'enc>,
    pub(crate) undef: LocalId,
    pub(crate) locals: DenseHashSet<LocalId>,
}

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn undefined_local_visitor_undefined_local_visitor(
        &self,
        locals: DenseHashSet<LocalId>,
    ) -> UndefinedLocalVisitor<'_, 'a, 'enc> {
        UndefinedLocalVisitor {
            self_: self,
            undef: LocalId::NONE,
            locals,
        }
    }
}

impl UndefinedLocalVisitor<'_, '_, '_> {
    pub fn check(&mut self, local: LocalId) {
        if self.undef.is_none() && self.locals.contains(&local) {
            self.undef = local;
        }
    }

    pub fn visit_ast_expr_local(&mut self, node: &AstExprLocal) -> bool {
        if !node.upvalue {
            self.check(node.local);
        }
        false
    }

    pub fn visit_ast_expr_function(&mut self, func_id: FuncId, node: &AstExprFunction) -> bool {
        let Some(f) = self.self_.functions.find(&func_id) else {
            LUAU_ASSERT!(false);
            return false;
        };

        for &uv in &f.upvals {
            let Some(uv_local) = self.self_.local(uv) else {
                continue;
            };
            let depth = uv_local.function_depth;
            LUAU_ASSERT!(depth < node.function_depth);

            if depth == node.function_depth.saturating_sub(1) {
                self.check(uv);
            }
        }
        false
    }
}

impl AstVisitor for UndefinedLocalVisitor<'_, '_, '_> {
    fn visit_expr_local(&mut self, _id: ExprId, _node: &AstExprNode, expr: &AstExprLocal) -> bool {
        self.visit_ast_expr_local(expr)
    }

    fn visit_expr_function(
        &mut self,
        _id: ExprId,
        func_id: FuncId,
        _node: &AstExprNode,
        func: &AstExprFunction,
    ) -> bool {
        self.visit_ast_expr_function(func_id, func)
    }
}
