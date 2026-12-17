//! Arena-backed Luau type annotation node (`AstTypeNode` + `AstTypeKind`).
//!
//! Replaces the legacy C++ `AstType : AstNode` inheritance hierarchy and RTTI
//! downcasts with a safe, `Copy`, `Drop`-free tagged enum stored in
//! [`crate::arena::AstArena`] and addressed by 4-byte [`crate::arena::TypeId`]
//! handles.
//!
//! The two largest variants (`Reference` and `Function`) store their payloads
//! in flat side pools on [`crate::arena::AstArena`] addressed by 4-byte
//! [`crate::arena::TypeReferenceId`] and [`crate::arena::TypeFunctionId`]
//! handles, keeping `size_of::<AstTypeNode>()` compact (40 bytes on 64-bit
//! targets) with zero per-node heap allocations.

use crate::arena::{TypeFunctionId, TypeReferenceId};
use crate::records::ast_type_error::AstTypeError;
use crate::records::ast_type_group::AstTypeGroup;
use crate::records::ast_type_intersection::AstTypeIntersection;
use crate::records::ast_type_optional::AstTypeOptional;
use crate::records::ast_type_singleton_bool::AstTypeSingletonBool;
use crate::records::ast_type_singleton_string::AstTypeSingletonString;
use crate::records::ast_type_table::AstTypeTable;
use crate::records::ast_type_typeof::AstTypeTypeof;
use crate::records::ast_type_union::AstTypeUnion;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstTypeNode {
    pub location: Location,
    pub kind: AstTypeKind,
}

impl AstTypeNode {
    #[inline]
    pub const fn new(location: Location, kind: AstTypeKind) -> Self {
        Self { location, kind }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum AstTypeKind {
    Reference(TypeReferenceId),
    Table(AstTypeTable),
    Function(TypeFunctionId),
    Typeof(AstTypeTypeof),
    Optional(AstTypeOptional),
    Union(AstTypeUnion),
    Intersection(AstTypeIntersection),
    SingletonBool(AstTypeSingletonBool),
    SingletonString(AstTypeSingletonString),
    Group(AstTypeGroup),
    Error(AstTypeError),
}
