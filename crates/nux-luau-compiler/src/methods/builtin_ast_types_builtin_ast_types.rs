use crate::records::builtin_ast_types::BuiltinAstTypes;
use nux_luau_ast::records::ast_array::AstArray;
use nux_luau_ast::records::ast_name::AstName;
use nux_luau_ast::records::ast_type_reference::AstTypeReference;
use nux_luau_ast::records::location::Location;

impl BuiltinAstTypes {
    pub fn new(host_vector_type_name: AstName) -> Self {
        let loc = Location::default();
        let empty_arr = AstArray::default();

        let make_ref = |name: AstName| {
            AstTypeReference::new(
                loc,
                None,
                name,
                None,
                loc,
                false,
                empty_arr,
                core::ptr::null_mut(),
            )
        };

        Self {
            boolean_type: make_ref(AstName::new()),
            number_type: make_ref(AstName::new()),
            integer_type: make_ref(AstName::new()),
            string_type: make_ref(AstName::new()),
            vector_type: make_ref(AstName::new()),
            host_vector_type: make_ref(host_vector_type_name),
        }
    }
}
