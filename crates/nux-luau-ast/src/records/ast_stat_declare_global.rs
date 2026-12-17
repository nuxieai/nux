use crate::arena::TypeId;
use crate::records::ast_name::AstName;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatDeclareGlobal {
    pub name: AstName,
    pub name_location: Location,
    pub type_: TypeId,
}
