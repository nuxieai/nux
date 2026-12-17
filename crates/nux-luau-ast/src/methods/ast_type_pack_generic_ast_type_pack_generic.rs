use crate::records::ast_name::AstName;
use crate::records::ast_type_pack_generic::AstTypePackGeneric;

impl AstTypePackGeneric {
    pub fn new(generic_name: AstName) -> Self {
        Self { generic_name }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_pack_generic_ast_type_pack_generic(generic_name: AstName) -> AstTypePackGeneric {
    AstTypePackGeneric::new(generic_name)
}
