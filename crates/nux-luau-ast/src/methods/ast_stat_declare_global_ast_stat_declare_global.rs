use crate::arena::TypeId;
use crate::records::ast_name::AstName;
use crate::records::ast_stat_declare_global::AstStatDeclareGlobal;
use crate::records::location::Location;

impl AstStatDeclareGlobal {
    pub fn new(name: AstName, name_location: Location, type_: TypeId) -> Self {
        Self {
            name,
            name_location,
            type_,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_declare_global_ast_stat_declare_global(
    name: AstName,
    name_location: Location,
    type_: TypeId,
) -> AstStatDeclareGlobal {
    AstStatDeclareGlobal::new(name, name_location, type_)
}
