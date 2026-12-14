#[allow(non_camel_case_types)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Builtin {
    pub(crate) object: nuxie_luau_ast::records::ast_name::AstName,
    pub(crate) method: nuxie_luau_ast::records::ast_name::AstName,
}
