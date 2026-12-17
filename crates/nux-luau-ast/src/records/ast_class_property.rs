use crate::arena::TypeId;
use crate::records::ast_name::AstName;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstClassProperty {
    pub qualifier_location: Location,
    pub name: AstName,
    pub name_location: Location,
    pub type_colon_location: Option<Location>,
    pub ty: TypeId,
}

impl Default for AstClassProperty {
    fn default() -> Self {
        Self {
            qualifier_location: Location::default(),
            name: AstName::new(),
            name_location: Location::default(),
            type_colon_location: None,
            ty: TypeId::NONE,
        }
    }
}
