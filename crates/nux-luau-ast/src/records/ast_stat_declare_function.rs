//! Faithful port of Luau `AstStatDeclareFunction : AstStat`
//! (`Ast/include/Luau/Ast.h`). Hand-ported (false-blocked via the bare-name
//! `AstAttr::Type` resolution). The two constructors and the
//! `visit`/`isCheckedFunction`/`has_attribute`/`get_attribute` methods are
//! separate items.

use crate::arena::{AstSlice, AttrId, GenericTypeId, GenericTypePackId, TypePackId};
use crate::records::ast_name::AstName;
use crate::records::ast_stat::AstStat;
use crate::records::ast_type_list::AstTypeList;
use crate::records::location::Location;
use crate::type_aliases::ast_argument_name::AstArgumentName;

#[repr(C)]
#[derive(Debug, Clone)]
pub struct AstStatDeclareFunction {
    pub base: AstStat,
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

impl crate::rtti::AstNodeClass for AstStatDeclareFunction {
    const CLASS_INDEX: i32 = crate::rtti::ast_rtti_index("AstStatDeclareFunction");
}
