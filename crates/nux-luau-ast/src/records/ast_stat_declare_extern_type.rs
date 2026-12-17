use crate::arena::{AstSlice, TableIndexerId};
use crate::records::ast_declared_extern_type_property::AstDeclaredExternTypeProperty;
use crate::records::ast_name::AstName;

#[derive(Debug, Clone, Copy)]
pub struct AstStatDeclareExternType {
    pub name: AstName,
    pub super_name: Option<AstName>,
    pub props: AstSlice<AstDeclaredExternTypeProperty>,
    pub indexer: TableIndexerId,
}
