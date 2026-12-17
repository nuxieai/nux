//! Arena-backed Luau statement node (`AstStatNode` + `AstStatKind`).
//!
//! Replaces the legacy C++ `AstStat : AstNode` inheritance hierarchy and RTTI
//! downcasts with a safe, `Copy`, `Drop`-free tagged enum stored in
//! [`crate::arena::AstArena`] and addressed by 4-byte [`crate::arena::StatId`]
//! handles.
//!
//! Compact statement payloads (`Block`, `Break`, `Continue`, `Expr`, `Return`,
//! `Function`, `Repeat`) are stored inline inside [`AstStatKind`]; larger
//! statement payloads live in flat side pools on [`crate::arena::AstArena`]
//! addressed by 4-byte handles, keeping `size_of::<AstStatNode>()` `<= 48`
//! bytes with zero per-node heap allocations.

use crate::arena::{
    BlockId, StatAssignId, StatClassId, StatCompoundAssignId, StatDeclareExternTypeId,
    StatDeclareFunctionId, StatDeclareGlobalId, StatErrorId, StatForId, StatForInId, StatIfId,
    StatLocalFunctionId, StatLocalId, StatTypeAliasId, StatTypeFunctionId, StatWhileId,
};
use crate::records::ast_stat_break::AstStatBreak;
use crate::records::ast_stat_continue::AstStatContinue;
use crate::records::ast_stat_expr::AstStatExpr;
use crate::records::ast_stat_function::AstStatFunction;
use crate::records::ast_stat_repeat::AstStatRepeat;
use crate::records::ast_stat_return::AstStatReturn;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstStatNode {
    pub location: Location,
    pub has_semicolon: bool,
    pub kind: AstStatKind,
}

impl AstStatNode {
    #[inline]
    pub const fn new(location: Location, kind: AstStatKind) -> Self {
        Self {
            location,
            has_semicolon: false,
            kind,
        }
    }

    #[inline]
    pub const fn with_semicolon(
        location: Location,
        has_semicolon: bool,
        kind: AstStatKind,
    ) -> Self {
        Self {
            location,
            has_semicolon,
            kind,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum AstStatKind {
    Block(BlockId),
    If(StatIfId),
    While(StatWhileId),
    Repeat(AstStatRepeat),
    Break(AstStatBreak),
    Continue(AstStatContinue),
    Return(AstStatReturn),
    Expr(AstStatExpr),
    Local(StatLocalId),
    For(StatForId),
    ForIn(StatForInId),
    Assign(StatAssignId),
    CompoundAssign(StatCompoundAssignId),
    Function(AstStatFunction),
    LocalFunction(StatLocalFunctionId),
    TypeAlias(StatTypeAliasId),
    TypeFunction(StatTypeFunctionId),
    DeclareGlobal(StatDeclareGlobalId),
    DeclareFunction(StatDeclareFunctionId),
    DeclareExternType(StatDeclareExternTypeId),
    Class(StatClassId),
    Error(StatErrorId),
}
