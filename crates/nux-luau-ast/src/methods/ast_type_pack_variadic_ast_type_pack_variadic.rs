use crate::arena::TypeId;
use crate::records::ast_type_pack_variadic::AstTypePackVariadic;

impl AstTypePackVariadic {
    pub fn new(variadic_type: TypeId) -> Self {
        Self { variadic_type }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_pack_variadic_ast_type_pack_variadic(variadic_type: TypeId) -> AstTypePackVariadic {
    AstTypePackVariadic::new(variadic_type)
}
