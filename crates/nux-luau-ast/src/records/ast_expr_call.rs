use crate::arena::{AstSlice, ExprId};
use crate::records::ast_type_or_pack::AstTypeOrPack;
use crate::records::location::Location;

#[derive(Debug, Clone, Copy)]
pub struct AstExprCall {
    pub func: ExprId,
    pub type_arguments: AstSlice<AstTypeOrPack>,
    pub args: AstSlice<ExprId>,
    pub self_: bool,
    pub arg_location: Location,
}
