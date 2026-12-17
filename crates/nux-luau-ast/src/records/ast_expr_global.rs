use crate::records::ast_name::AstName;

#[derive(Debug, Clone, Copy)]
pub struct AstExprGlobal {
    pub name: AstName,
}
