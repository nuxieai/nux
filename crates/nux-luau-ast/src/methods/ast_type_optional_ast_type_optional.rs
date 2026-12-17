use crate::arena::TypeId;
use crate::records::ast_type_optional::AstTypeOptional;

impl AstTypeOptional {
    pub fn new() -> Self {
        Self {
            type_: TypeId::NONE,
        }
    }
}

impl Default for AstTypeOptional {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(non_snake_case)]
pub fn ast_type_optional_ast_type_optional() -> AstTypeOptional {
    AstTypeOptional::new()
}
