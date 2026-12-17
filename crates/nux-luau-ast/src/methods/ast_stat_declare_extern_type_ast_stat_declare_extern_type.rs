use crate::arena::{AstSlice, TableIndexerId};
use crate::records::ast_declared_extern_type_property::AstDeclaredExternTypeProperty;
use crate::records::ast_name::AstName;
use crate::records::ast_stat_declare_extern_type::AstStatDeclareExternType;

impl AstStatDeclareExternType {
    pub fn new(
        name: AstName,
        super_name: Option<AstName>,
        props: AstSlice<AstDeclaredExternTypeProperty>,
        indexer: TableIndexerId,
    ) -> Self {
        Self {
            name,
            super_name,
            props,
            indexer,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_declare_extern_type_ast_stat_declare_extern_type(
    name: AstName,
    super_name: Option<AstName>,
    props: AstSlice<AstDeclaredExternTypeProperty>,
    indexer: TableIndexerId,
) -> AstStatDeclareExternType {
    AstStatDeclareExternType::new(name, super_name, props, indexer)
}
