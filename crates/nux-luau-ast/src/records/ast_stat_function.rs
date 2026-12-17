use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_function::AstExprFunction;

#[derive(Debug, Clone, Copy)]
pub struct AstStatFunction {
    pub name: *mut AstExpr,
    pub func: *mut AstExprFunction,
}
