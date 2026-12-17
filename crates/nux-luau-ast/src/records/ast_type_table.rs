use crate::arena::{AstSlice, TableIndexerId};
use crate::records::ast_table_prop::AstTableProp;

#[derive(Debug, Clone, Copy)]
pub struct AstTypeTable {
    pub props: AstSlice<AstTableProp>,
    pub indexer: TableIndexerId,
}
