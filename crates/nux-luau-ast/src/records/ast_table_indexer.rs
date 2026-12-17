use crate::arena::TypeId;
use crate::enums::ast_table_access::AstTableAccess;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstTableIndexer {
    pub index_type: TypeId,
    pub result_type: TypeId,
    pub location: Location,
    pub access: AstTableAccess,
    pub access_location: Option<Location>,
}

impl Default for AstTableIndexer {
    fn default() -> Self {
        Self {
            index_type: TypeId::NONE,
            result_type: TypeId::NONE,
            location: Location::default(),
            access: AstTableAccess::ReadWrite,
            access_location: None,
        }
    }
}
