use crate::arena::{AstSlice, GenericTypeId, GenericTypePackId, TypeId};
use crate::records::ast_name::AstName;
use crate::records::ast_stat::AstStat;
use crate::records::location::Location;

#[repr(C)]
#[derive(Debug, Clone)]
pub struct AstStatTypeAlias {
    pub base: AstStat,
    pub name: AstName,
    pub name_location: Location,
    pub generics: AstSlice<GenericTypeId>,
    pub generic_packs: AstSlice<GenericTypePackId>,
    pub type_ptr: TypeId,
    pub exported: bool,
}

impl crate::rtti::AstNodeClass for AstStatTypeAlias {
    const CLASS_INDEX: i32 = crate::rtti::ast_rtti_index("AstStatTypeAlias");
}
