//! Faithful port of Luau `AstStatDeclareFunction` payload (`Ast/include/Luau/Ast.h`).

use crate::arena::{AstSlice, AttrId, GenericTypeId, GenericTypePackId, TypePackId};
use crate::records::ast_name::AstName;
use crate::records::ast_type_list::AstTypeList;
use crate::records::location::Location;
use crate::type_aliases::ast_argument_name::AstArgumentName;

#[derive(Debug, Clone, Copy)]
pub struct AstStatDeclareFunction {
    pub attributes: AstSlice<AttrId>,
    pub name: AstName,
    pub name_location: Location,
    pub generics: AstSlice<GenericTypeId>,
    pub generic_packs: AstSlice<GenericTypePackId>,
    pub params: AstTypeList,
    pub param_names: AstSlice<AstArgumentName>,
    pub vararg: bool,
    pub vararg_location: Location,
    pub ret_types: TypePackId,
}
