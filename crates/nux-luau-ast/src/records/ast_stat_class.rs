use crate::arena::{AstSlice, LocalId};
use crate::records::ast_expr::AstExpr;
use crate::type_aliases::ast_class_member::AstClassMember;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AstStatClass {
    pub name: LocalId,
    pub super_: *mut AstExpr,
    pub members: AstSlice<AstClassMember>,
    pub exported: bool,
}
