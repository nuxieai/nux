use crate::records::compiler::Compiler;
use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprNode;
use nux_luau_ast::records::ast_stat::AstStatNode;
use nux_luau_ast::records::ast_stat_return::AstStatReturn;
use nux_luau_ast::records::ast_visitor::AstVisitor;

#[derive(Debug)]
pub struct ReturnVisitor<'b, 'a, 'enc> {
    pub(crate) self_: &'b mut Compiler<'a, 'enc>,
    pub(crate) returns_one: bool,
}

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn return_visitor_return_visitor(&mut self) -> ReturnVisitor<'_, 'a, 'enc> {
        ReturnVisitor {
            self_: self,
            returns_one: true,
        }
    }
}

impl ReturnVisitor<'_, '_, '_> {
    pub fn visit_ast_stat_return(&mut self, stat: &AstStatReturn) -> bool {
        self.returns_one &= matches!(
            self.self_.arena.exprs(stat.list),
            [expr] if !self.self_.is_expr_mult_ret(*expr)
        );
        false
    }
}

impl AstVisitor for ReturnVisitor<'_, '_, '_> {
    fn visit_expr(&mut self, _id: ExprId, _node: &AstExprNode) -> bool {
        false
    }

    fn visit_stat_return(&mut self, _node: &AstStatNode, stat: &AstStatReturn) -> bool {
        self.visit_ast_stat_return(stat)
    }
}
