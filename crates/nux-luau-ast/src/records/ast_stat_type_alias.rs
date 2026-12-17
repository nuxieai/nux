use crate::arena::{AstSlice, GenericTypeId, GenericTypePackId, TypeId};
use crate::records::ast_name::AstName;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatTypeAlias {
    pub name: AstName,
    pub name_location: Location,
    pub generics: AstSlice<GenericTypeId>,
    pub generic_packs: AstSlice<GenericTypePackId>,
    pub type_ptr: TypeId,
    pub exported: bool,
}
