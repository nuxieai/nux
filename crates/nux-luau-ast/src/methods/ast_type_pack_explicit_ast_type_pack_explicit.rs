use crate::records::ast_type_list::AstTypeList;
use crate::records::ast_type_pack_explicit::AstTypePackExplicit;

impl AstTypePackExplicit {
    pub fn new(type_list: AstTypeList) -> Self {
        Self { type_list }
    }
}

#[allow(non_snake_case)]
pub fn ast_type_pack_explicit_ast_type_pack_explicit(
    type_list: AstTypeList,
) -> AstTypePackExplicit {
    AstTypePackExplicit::new(type_list)
}
