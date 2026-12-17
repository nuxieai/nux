use crate::records::ast_array::AstArray;
use crate::records::ast_expr::AstExpr;
use crate::records::ast_stat_return::AstStatReturn;

impl AstStatReturn {
    pub fn new(list: AstArray<*mut AstExpr>) -> Self {
        Self { list }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_return_ast_stat_return(list: AstArray<*mut AstExpr>) -> AstStatReturn {
    AstStatReturn::new(list)
}
