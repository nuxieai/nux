use crate::arena::AstSlice;
use crate::records::ast_expr_table::{AstExprTable, Item};

impl AstExprTable {
    pub const fn new(items: AstSlice<Item>) -> Self {
        Self { items }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_table_ast_expr_table(items: AstSlice<Item>) -> AstExprTable {
    AstExprTable::new(items)
}
