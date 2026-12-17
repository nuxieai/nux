//! Faithful port of Luau `AstExprFunction : AstExpr` (`Ast/include/Luau/Ast.h`).
//!
//! Hand-ported (false-blocked via the bare-name `AstAttr::Type` resolution).
//! `AstLocal* self` -> `self_` (Rust keyword). `std::optional<Location>` ->
//! `Option<Location>`. The two constructors and the
//! `has_native_attribute`/`has_attribute`/`get_attribute`/`visit` methods are
//! separate items.

use crate::arena::{AstSlice, AttrId, GenericTypeId, GenericTypePackId, LocalId, TypePackId};
use crate::records::ast_expr::AstExpr;
use crate::records::ast_name::AstName;
use crate::records::ast_stat_block::AstStatBlock;
use crate::records::location::Location;

#[repr(C)]
#[derive(Debug, Clone)]
pub struct AstExprFunction {
    pub base: AstExpr,
    pub attributes: AstSlice<AttrId>,
    pub generics: AstSlice<GenericTypeId>,
    pub generic_packs: AstSlice<GenericTypePackId>,
    pub self_: LocalId,
    pub args: AstSlice<LocalId>,
    pub return_annotation: TypePackId,
    pub vararg: bool,
    pub vararg_location: Location,
    pub vararg_annotation: TypePackId,
    pub body: *mut AstStatBlock,
    pub function_depth: usize,
    pub debugname: AstName,
    pub arg_location: Option<Location>,
}

impl crate::rtti::AstNodeClass for AstExprFunction {
    const CLASS_INDEX: i32 = crate::rtti::ast_rtti_index("AstExprFunction");
}
