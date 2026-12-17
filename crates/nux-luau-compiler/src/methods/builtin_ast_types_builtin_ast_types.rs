use crate::records::builtin_ast_types::{BuiltinAstTypes, ResolvedType};
use nux_luau_ast::records::ast_name::AstName;

impl BuiltinAstTypes {
    pub fn new(host_vector_type_name: AstName) -> Self {
        Self {
            boolean_type: ResolvedType::Boolean,
            number_type: ResolvedType::Number,
            integer_type: ResolvedType::Integer,
            string_type: ResolvedType::String,
            vector_type: ResolvedType::Vector,
            host_vector_type: host_vector_type_name,
        }
    }
}
