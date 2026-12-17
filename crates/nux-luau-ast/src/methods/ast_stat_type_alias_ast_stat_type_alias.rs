use crate::arena::{AstSlice, GenericTypeId, GenericTypePackId, TypeId};
use crate::records::ast_name::AstName;
use crate::records::ast_stat_type_alias::AstStatTypeAlias;
use crate::records::location::Location;

impl AstStatTypeAlias {
    pub fn new_simple(
        name: AstName,
        name_location: Location,
        generics: AstSlice<GenericTypeId>,
        generic_packs: AstSlice<GenericTypePackId>,
        type_: TypeId,
        exported: bool,
    ) -> Self {
        Self {
            name,
            name_location,
            generics,
            generic_packs,
            type_ptr: type_,
            exported,
        }
    }
}

#[allow(non_snake_case)]
pub fn ast_stat_type_alias_ast_stat_type_alias(
    name: AstName,
    name_location: Location,
    generics: AstSlice<GenericTypeId>,
    generic_packs: AstSlice<GenericTypePackId>,
    type_: TypeId,
    exported: bool,
) -> AstStatTypeAlias {
    AstStatTypeAlias::new_simple(
        name,
        name_location,
        generics,
        generic_packs,
        type_,
        exported,
    )
}
