use nux_luau_ast::arena::ExprId;
use nux_luau_ast::records::ast_expr::AstExprNode;
use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_visitor::AstVisitor;

#[derive(Debug)]
pub struct FenvVisitor<'a> {
    pub(crate) getfenv_name: AstName,
    pub(crate) setfenv_name: AstName,
    pub(crate) getfenv_used: &'a mut bool,
    pub(crate) setfenv_used: &'a mut bool,
}

impl<'a> FenvVisitor<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn fenv_visitor(
        getfenv_name: AstName,
        setfenv_name: AstName,
        getfenv_used: &'a mut bool,
        setfenv_used: &'a mut bool,
    ) -> Self {
        FenvVisitor {
            getfenv_name,
            setfenv_name,
            getfenv_used,
            setfenv_used,
        }
    }
}

impl<'a> AstVisitor for FenvVisitor<'a> {
    fn visit_expr_global(
        &mut self,
        _id: ExprId,
        _node: &AstExprNode,
        node: &AstExprGlobal,
    ) -> bool {
        if !self.getfenv_name.is_empty() && node.name == self.getfenv_name {
            *self.getfenv_used = true;
        }
        if !self.setfenv_name.is_empty() && node.name == self.setfenv_name {
            *self.setfenv_used = true;
        }
        false
    }
}
