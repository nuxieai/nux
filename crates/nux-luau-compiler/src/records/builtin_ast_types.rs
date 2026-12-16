use nux_luau_ast::records::ast_array::AstArray;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_type::AstType;
use nux_luau_ast::records::ast_type_reference::AstTypeReference;
use nux_luau_ast::records::location::Location;
use nux_luau_common::enums::luau_bytecode_type::{
    LuauBytecodeType, LBC_TYPE_BOOLEAN, LBC_TYPE_INTEGER, LBC_TYPE_NUMBER, LBC_TYPE_STRING,
    LBC_TYPE_VECTOR,
};

#[allow(non_camel_case_types)]
#[derive(Debug, Clone)]
pub struct BuiltinAstTypes {
    pub boolean_type: AstTypeReference,
    pub number_type: AstTypeReference,
    pub integer_type: AstTypeReference,
    pub string_type: AstTypeReference,
    pub vector_type: AstTypeReference,
    pub host_vector_type: AstTypeReference,
}

impl BuiltinAstTypes {
    /// Identify synthetic builtin type-reference sentinels by pointer identity.
    ///
    /// Matching these sentinels explicitly preserves C++ Luau's behavior where
    /// user-declared type aliases or generic parameters (e.g. `type number = ...`)
    /// never shadow inferred primitive types, without mutating `AstNameTable`.
    #[inline]
    pub fn builtin_primitive(
        &self,
        ty: *const AstType,
    ) -> Option<(&'static str, LuauBytecodeType)> {
        if core::ptr::eq(ty, (&raw const self.boolean_type).cast()) {
            Some(("boolean", LBC_TYPE_BOOLEAN))
        } else if core::ptr::eq(ty, (&raw const self.number_type).cast()) {
            Some(("number", LBC_TYPE_NUMBER))
        } else if core::ptr::eq(ty, (&raw const self.integer_type).cast()) {
            Some(("integer", LBC_TYPE_INTEGER))
        } else if core::ptr::eq(ty, (&raw const self.string_type).cast()) {
            Some(("string", LBC_TYPE_STRING))
        } else if core::ptr::eq(ty, (&raw const self.vector_type).cast()) {
            Some(("vector", LBC_TYPE_VECTOR))
        } else {
            None
        }
    }
}

impl Default for BuiltinAstTypes {
    fn default() -> Self {
        Self::new(AstName::new())
    }
}
