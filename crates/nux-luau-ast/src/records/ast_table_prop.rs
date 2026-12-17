use crate::arena::TypeId;
use crate::enums::ast_table_access::AstTableAccess;
use crate::records::ast_name::AstName;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstTableProp {
    pub name: AstName,
    pub location: Location,
    pub r#type: TypeId,
    pub access: AstTableAccess,
    pub access_location: Option<Location>,
}
