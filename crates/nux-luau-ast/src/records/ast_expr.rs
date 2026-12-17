//! Arena-backed Luau expression node (`AstExprNode` + `AstExprKind`).
//!
//! Replaces the legacy C++ `AstExpr : AstNode` inheritance hierarchy and RTTI
//! downcasts with a safe, `Copy`, `Drop`-free tagged enum stored in
//! [`crate::arena::AstArena`] and addressed by 4-byte [`crate::arena::ExprId`]
//! handles.
//!
//! Compact expression payloads are stored inline inside [`AstExprKind`]; larger
//! expression payloads (`Call`, `IndexName`, `Function`) live in flat side
//! pools on [`crate::arena::AstArena`] addressed by 4-byte handles, keeping
//! `size_of::<AstExprNode>()` `<= 48` bytes with zero per-node heap
//! allocations.

use crate::arena::{ExprCallId, ExprIndexNameId, FuncId};
use crate::records::ast_expr_binary::AstExprBinary;
use crate::records::ast_expr_constant_bool::AstExprConstantBool;
use crate::records::ast_expr_constant_integer::AstExprConstantInteger;
use crate::records::ast_expr_constant_nil::AstExprConstantNil;
use crate::records::ast_expr_constant_number::AstExprConstantNumber;
use crate::records::ast_expr_constant_string::AstExprConstantString;
use crate::records::ast_expr_error::AstExprError;
use crate::records::ast_expr_global::AstExprGlobal;
use crate::records::ast_expr_group::AstExprGroup;
use crate::records::ast_expr_if_else::AstExprIfElse;
use crate::records::ast_expr_index_expr::AstExprIndexExpr;
use crate::records::ast_expr_instantiate::AstExprInstantiate;
use crate::records::ast_expr_interp_string::AstExprInterpString;
use crate::records::ast_expr_local::AstExprLocal;
use crate::records::ast_expr_table::AstExprTable;
use crate::records::ast_expr_type_assertion::AstExprTypeAssertion;
use crate::records::ast_expr_unary::AstExprUnary;
use crate::records::ast_expr_varargs::AstExprVarargs;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstExprNode {
    pub location: Location,
    pub kind: AstExprKind,
}

impl AstExprNode {
    #[inline]
    pub const fn new(location: Location, kind: AstExprKind) -> Self {
        Self { location, kind }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum AstExprKind {
    Group(AstExprGroup),
    ConstantNil(AstExprConstantNil),
    ConstantBool(AstExprConstantBool),
    ConstantNumber(AstExprConstantNumber),
    ConstantInteger(AstExprConstantInteger),
    ConstantString(AstExprConstantString),
    Local(AstExprLocal),
    Global(AstExprGlobal),
    Varargs(AstExprVarargs),
    Call(ExprCallId),
    IndexName(ExprIndexNameId),
    IndexExpr(AstExprIndexExpr),
    Function(FuncId),
    Table(AstExprTable),
    Unary(AstExprUnary),
    Binary(AstExprBinary),
    TypeAssertion(AstExprTypeAssertion),
    IfElse(AstExprIfElse),
    InterpString(AstExprInterpString),
    Instantiate(AstExprInstantiate),
    Error(AstExprError),
}
