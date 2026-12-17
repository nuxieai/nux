use crate::records::ast_name::AstName;

#[derive(Debug, Clone, Copy)]
pub struct AstTypePackGeneric {
    pub generic_name: AstName,
}
