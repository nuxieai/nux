use crate::arena::{ExprId, FuncId};
use crate::records::ast_stat_function::AstStatFunction;

impl AstStatFunction {
    pub const fn new(name: ExprId, func: FuncId) -> Self {
        Self { name, func }
    }
}

#[allow(non_snake_case)]
pub const fn ast_stat_function_ast_stat_function(name: ExprId, func: FuncId) -> AstStatFunction {
    AstStatFunction::new(name, func)
}
