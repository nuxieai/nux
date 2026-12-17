use crate::arena::{AstSlice, ExprId};
use crate::records::ast_stat_return::AstStatReturn;

impl AstStatReturn {
    pub const fn new(list: AstSlice<ExprId>) -> Self {
        Self { list }
    }
}

#[allow(non_snake_case)]
pub const fn ast_stat_return_ast_stat_return(list: AstSlice<ExprId>) -> AstStatReturn {
    AstStatReturn::new(list)
}
