use crate::arena::LocalId;
use crate::records::ast_expr_function::AstExprFunction;
use crate::records::ast_stat_local_function::AstStatLocalFunction;
use crate::records::position::Position;

impl AstStatLocalFunction {
    pub fn new(
        name: LocalId,
        func: *mut AstExprFunction,
        is_const: bool,
        const_keyword_begin: Position,
    ) -> Self {
        Self {
            name,
            func,
            is_const,
            const_keyword_begin,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_local_function_ast_stat_local_function(
    name: LocalId,
    func: *mut AstExprFunction,
    is_const: bool,
    const_keyword_begin: Position,
) -> AstStatLocalFunction {
    AstStatLocalFunction::new(name, func, is_const, const_keyword_begin)
}
