use crate::arena::TypeId;
use crate::records::ast_generic_type::AstGenericType;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;
use crate::records::location::Location;

impl AstGenericType {
    pub fn new(location: Location, name: AstName, default_value: TypeId) -> Self {
        Self {
            base: AstNode {
                class_index: -1,
                location,
            },
            name,
            default_value,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_generic_type_ast_generic_type(
    location: Location,
    name: AstName,
    default_value: TypeId,
) -> AstGenericType {
    AstGenericType::new(location, name, default_value)
}
