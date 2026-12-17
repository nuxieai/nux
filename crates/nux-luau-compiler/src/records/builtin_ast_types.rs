use nux_luau_ast::arena::{AstSlice, GenericTypeId, TypeId};
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_common::enums::luau_bytecode_type::{
    LuauBytecodeType, LBC_TYPE_BOOLEAN, LBC_TYPE_INTEGER, LBC_TYPE_NUMBER, LBC_TYPE_STRING,
    LBC_TYPE_VECTOR,
};
use nux_luau_common::records::dense_hash_table::DenseDefault;

/// Safe resolved type reference carried through compiler type inference.
///
/// Replaces raw `*const AstType` pointers (which mixed real AST nodes with
/// addresses of synthetic `BuiltinAstTypes` sentinels) with an explicit tagged
/// enum. Primitive variants preserve C++ Luau's behavior where user-declared
/// type aliases or generic parameters (e.g. `type number = ...`) never shadow
/// inferred primitive types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ResolvedType {
    #[default]
    None,
    Ast(TypeId),
    Boolean,
    Number,
    Integer,
    String,
    Vector,
}

impl ResolvedType {
    #[inline]
    pub const fn from_type_id(id: TypeId) -> Self {
        if id.is_some() {
            Self::Ast(id)
        } else {
            Self::None
        }
    }
}

impl DenseDefault for ResolvedType {
    #[inline]
    fn dense_default() -> Self {
        Self::None
    }
}

/// Safe in-scope type-alias binding recorded during `TypeMapVisitor` traversal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeAliasBinding {
    pub type_id: TypeId,
    pub generics: AstSlice<GenericTypeId>,
}

/// `DenseHashMap` value slot for scoped type aliases (`None` represents an
/// out-of-scope or popped alias).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TypeAliasSlot(pub Option<TypeAliasBinding>);

impl DenseDefault for TypeAliasSlot {
    #[inline]
    fn dense_default() -> Self {
        Self(None)
    }
}

#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy)]
pub struct BuiltinAstTypes {
    pub boolean_type: ResolvedType,
    pub number_type: ResolvedType,
    pub integer_type: ResolvedType,
    pub string_type: ResolvedType,
    pub vector_type: ResolvedType,
    pub host_vector_type: AstName,
}

impl BuiltinAstTypes {
    /// Identify synthetic builtin primitive types without forging pointers or
    /// mutating `AstNameTable`.
    #[inline]
    pub const fn builtin_primitive(
        &self,
        ty: ResolvedType,
    ) -> Option<(&'static str, LuauBytecodeType)> {
        match ty {
            ResolvedType::Boolean => Some(("boolean", LBC_TYPE_BOOLEAN)),
            ResolvedType::Number => Some(("number", LBC_TYPE_NUMBER)),
            ResolvedType::Integer => Some(("integer", LBC_TYPE_INTEGER)),
            ResolvedType::String => Some(("string", LBC_TYPE_STRING)),
            ResolvedType::Vector => Some(("vector", LBC_TYPE_VECTOR)),
            ResolvedType::None | ResolvedType::Ast(_) => None,
        }
    }
}

impl Default for BuiltinAstTypes {
    fn default() -> Self {
        Self::new(AstName::new())
    }
}
