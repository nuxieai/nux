use crate::arena::TypeId;
use crate::enums::ast_table_access::AstTableAccess;
use crate::records::ast_name::AstName;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstDeclaredExternTypeProperty {
    pub name: AstName,
    pub name_location: Location,
    pub ty: TypeId,
    pub is_method: bool,
    pub location: Location,
    pub access: AstTableAccess,
}

impl Default for AstDeclaredExternTypeProperty {
    fn default() -> Self {
        Self {
            name: AstName::new(),
            name_location: Location::default(),
            ty: TypeId::NONE,
            is_method: false,
            location: Location::default(),
            access: AstTableAccess::ReadWrite,
        }
    }
}
