use crate::arena::TypeId;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;

#[derive(Debug, Clone)]
pub struct AstGenericType {
    pub base: AstNode,
    pub name: AstName,
    pub default_value: TypeId,
}
