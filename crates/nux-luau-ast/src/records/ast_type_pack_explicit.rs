use crate::records::ast_type_list::AstTypeList;

#[derive(Debug, Clone, Copy)]
pub struct AstTypePackExplicit {
    pub type_list: AstTypeList,
}
