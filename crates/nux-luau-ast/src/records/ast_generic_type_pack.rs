use crate::arena::TypePackId;
use crate::records::ast_name::AstName;
use crate::records::ast_node::AstNode;

#[repr(C)]
#[derive(Debug, Clone)]
pub struct AstGenericTypePack {
    pub base: AstNode,
    pub name: AstName,
    pub default_value: TypePackId,
}
