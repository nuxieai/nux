use nux_luau_ast::records::ast_expr_global::AstExprGlobal;
use nux_luau_ast::records::ast_visitor::AstVisitor;

#[derive(Debug)]
pub struct FenvVisitor<'a> {
    pub(crate) getfenv_used: &'a mut bool,
    pub(crate) setfenv_used: &'a mut bool,
}

impl<'a> FenvVisitor<'a> {
    #[allow(clippy::self_named_constructors)]
    pub fn fenv_visitor(getfenv_used: &'a mut bool, setfenv_used: &'a mut bool) -> Self {
        FenvVisitor {
            getfenv_used,
            setfenv_used,
        }
    }
}

impl<'a> AstVisitor for FenvVisitor<'a> {
    fn visit_expr_global(&mut self, node: &AstExprGlobal) -> bool {
        if node.name.operator_eq_c_char(c"getfenv".as_ptr()) {
            *self.getfenv_used = true;
        }
        if node.name.operator_eq_c_char(c"setfenv".as_ptr()) {
            *self.setfenv_used = true;
        }
        false
    }
}
