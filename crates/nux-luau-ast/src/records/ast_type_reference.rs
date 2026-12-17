use crate::arena::{AstSlice, LocalId};
use crate::records::ast_name::AstName;
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::location::Location;

#[derive(Debug, Clone)]
pub struct AstTypeReference {
    pub has_parameter_list: bool,
    pub prefix: Option<AstName>,
    pub prefix_location: Option<Location>,
    pub prefix_local: LocalId,
    pub name: AstName,
    pub name_location: Location,
    pub parameters: AstSlice<AstTypeOrPack>,
}
