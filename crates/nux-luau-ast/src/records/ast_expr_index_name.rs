use crate::arena::ExprId;
use crate::records::ast_name::AstName;
use crate::records::location::Location;
use crate::records::position::Position;

#[derive(Debug, Clone, Copy)]
pub struct AstExprIndexName {
    pub expr: ExprId,
    pub index: AstName,
    pub index_location: Location,
    pub op_position: Position,
    pub op: core::ffi::c_char,
}
