//! Faithful port of Luau `AstTypeFunction` (`Ast/include/Luau/Ast.h`).
//!
//! Stored inside [`crate::records::ast_type::AstTypeKind::Function`] in
//! [`crate::arena::AstArena`]. The constructors and the
//! `is_checked_function`/`has_attribute`/`get_attribute` methods live in
//! separate method files.

use crate::arena::{AstSlice, AttrId, GenericTypeId, GenericTypePackId, TypePackId};
use crate::records::ast_type_list::AstTypeList;
use crate::type_aliases::ast_argument_name::AstArgumentName;

#[derive(Debug, Clone)]
pub struct AstTypeFunction {
    pub attributes: AstSlice<AttrId>,
    pub generics: AstSlice<GenericTypeId>,
    pub generic_packs: AstSlice<GenericTypePackId>,
    pub arg_types: AstTypeList,
    pub arg_names: AstSlice<Option<AstArgumentName>>,
    pub return_types: TypePackId,
}
