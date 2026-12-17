use crate::arena::{AstSlice, LocalId};
use crate::records::ast_name::AstName;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::ast_type_reference::AstTypeReference;
use crate::records::location::Location;

impl AstTypeReference {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        prefix: Option<AstName>,
        name: AstName,
        prefix_location: Option<Location>,
        name_location: Location,
        has_parameter_list: bool,
        parameters: AstSlice<AstTypeOrPack>,
        prefix_local: LocalId,
    ) -> Self {
        Self {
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
    prefix: Option<AstName>,
    name: AstName,
    prefix_location: Option<Location>,
    name_location: Location,
    has_parameter_list: bool,
    parameters: AstSlice<AstTypeOrPack>,
    prefix_local: LocalId,
) -> AstTypeReference {
    AstTypeReference::new(
        prefix,
        name,
        prefix_location,
        name_location,
        has_parameter_list,
        parameters,
        prefix_local,
    )
}
