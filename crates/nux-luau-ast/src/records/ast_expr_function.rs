//! Arena-backed Luau function payload (`AstExprFunction`).
//!
//! Stored in [`crate::arena::AstArena`]'s flat `functions` pool addressed by
//! 4-byte [`crate::arena::FuncId`] handles, and referenced by both anonymous
//! function expressions (`AstExprKind::Function(FuncId)`) and function
//! statements/methods (`AstStatFunction`, `AstStatLocalFunction`,
//! `AstStatTypeFunction`, `AstClassMethod`).

use crate::arena::{
    AstSlice, AttrId, BlockId, GenericTypeId, GenericTypePackId, LocalId, TypePackId,
};
use crate::records::ast_name::AstName;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstExprFunction {
    pub location: Location,
    pub attributes: AstSlice<AttrId>,
    pub generics: AstSlice<GenericTypeId>,
    pub generic_packs: AstSlice<GenericTypePackId>,
    pub self_: LocalId,
    pub args: AstSlice<LocalId>,
    pub return_annotation: TypePackId,
    pub vararg: bool,
    pub vararg_location: Location,
    pub vararg_annotation: TypePackId,
    pub body: BlockId,
    pub function_depth: usize,
    pub debugname: AstName,
    pub arg_location: Option<Location>,
}
