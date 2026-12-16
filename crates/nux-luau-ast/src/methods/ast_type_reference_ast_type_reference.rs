use crate::records::ast_array::AstArray;
use crate::records::ast_local::AstLocal;
use crate::records::ast_name::AstName;
use crate::records::ast_type::AstType;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::ast_type_reference::AstTypeReference;
use crate::records::location::Location;
use crate::rtti::AstNodeClass;

impl AstTypeReference {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        location: Location,
        prefix: Option<AstName>,
        name: AstName,
        prefix_location: Option<Location>,
        name_location: Location,
        has_parameter_list: bool,
        parameters: AstArray<AstTypeOrPack>,
        prefix_local: *mut AstLocal,
    ) -> Self {
        Self {
            base: AstType {
                base: crate::records::ast_node::AstNode {
                    class_index: <Self as AstNodeClass>::CLASS_INDEX,
                    location,
                },
            },
            has_parameter_list,
            prefix,
            prefix_location,
            prefix_local,
            name,
            name_location,
            parameters,
        }
    }
}

#[allow(non_snake_case)]
#[allow(clippy::too_many_arguments)]
pub fn ast_type_reference_ast_type_reference(
    location: Location,
    prefix: Option<AstName>,
    name: AstName,
    prefix_location: Option<Location>,
    name_location: Location,
    has_parameter_list: bool,
    parameters: AstArray<AstTypeOrPack>,
    prefix_local: *mut AstLocal,
) -> AstTypeReference {
    AstTypeReference::new(
        location,
        prefix,
        name,
        prefix_location,
        name_location,
        has_parameter_list,
        parameters,
        prefix_local,
    )
}
