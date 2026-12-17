use crate::arena::TypePackId;
use crate::records::ast_generic_type_pack::AstGenericTypePack;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;
use crate::records::location::Location;

impl AstGenericTypePack {
    pub fn new(location: Location, name: AstName, default_value: TypePackId) -> Self {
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

#[export_name = "luaur_ast_generic_type_pack_ast_generic_type_pack"]
pub extern "C" fn ast_generic_type_pack_ast_generic_type_pack(
    location: Location,
    name: AstName,
    default_value: TypePackId,
) -> AstGenericTypePack {
    AstGenericTypePack::new(location, name, default_value)
}
