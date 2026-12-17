//! Arena-backed Luau type pack node (`AstTypePackNode` + `AstTypePackKind`).
//!
//! Replaces the legacy C++ `AstTypePack : AstNode` inheritance hierarchy and
//! RTTI downcasts with a safe tagged enum stored in [`crate::arena::AstArena`]
//! and addressed by 4-byte [`crate::arena::TypePackId`] handles.

use crate::records::ast_type_pack_explicit::AstTypePackExplicit;
use crate::records::ast_type_pack_generic::AstTypePackGeneric;
use crate::records::ast_type_pack_variadic::AstTypePackVariadic;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstTypePackNode {
    pub location: Location,
    pub kind: AstTypePackKind,
}

impl AstTypePackNode {
    #[inline]
    pub const fn new(location: Location, kind: AstTypePackKind) -> Self {
        Self { location, kind }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum AstTypePackKind {
    Explicit(AstTypePackExplicit),
    Variadic(AstTypePackVariadic),
    Generic(AstTypePackGeneric),
}
