use crate::arena::{AstSlice, ExprId};
use crate::records::ast_type_or_pack::AstTypeOrPack;

#[derive(Debug, Clone, Copy)]
pub struct AstExprInstantiate {
    pub expr: ExprId,
    pub type_arguments: AstSlice<AstTypeOrPack>,
}
