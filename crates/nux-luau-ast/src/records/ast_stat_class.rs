use crate::arena::{AstSlice, ExprId, LocalId};
use crate::type_aliases::ast_class_member::AstClassMember;

#[derive(Debug, Clone, Copy)]
pub struct AstStatClass {
    pub name: LocalId,
    pub super_: ExprId,
    pub members: AstSlice<AstClassMember>,
    pub exported: bool,
}
