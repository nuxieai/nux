use crate::records::ast_expr::AstExpr;
use crate::records::ast_expr_function::AstExprFunction;
use crate::records::ast_stat_function::AstStatFunction;

impl AstStatFunction {
    pub fn new(name: *mut AstExpr, func: *mut AstExprFunction) -> Self {
        Self { name, func }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_function_ast_stat_function(
    name: *mut AstExpr,
    func: *mut AstExprFunction,
) -> AstStatFunction {
    AstStatFunction::new(name, func)
}
