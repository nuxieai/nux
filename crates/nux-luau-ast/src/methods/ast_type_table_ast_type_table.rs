use crate::arena::{AstSlice, TableIndexerId};
use crate::records::ast_table_prop::AstTableProp;
use crate::records::ast_type_table::AstTypeTable;

impl AstTypeTable {
    pub fn new(props: AstSlice<AstTableProp>, indexer: TableIndexerId) -> Self {
        Self { props, indexer }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_table_ast_type_table(
    props: AstSlice<AstTableProp>,
    indexer: TableIndexerId,
) -> AstTypeTable {
    AstTypeTable::new(props, indexer)
}
