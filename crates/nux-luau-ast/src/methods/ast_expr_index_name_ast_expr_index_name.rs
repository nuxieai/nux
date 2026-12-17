use crate::arena::ExprId;
use crate::records::ast_expr_index_name::AstExprIndexName;
use crate::records::ast_name::AstName;
use crate::records::location::Location;
use crate::records::position::Position;

impl AstExprIndexName {
    pub const fn new(
        expr: ExprId,
        index: AstName,
        index_location: Location,
        op_position: Position,
        op: core::ffi::c_char,
    ) -> Self {
        Self {
            expr,
            index,
            index_location,
            op_position,
            op,
        }
    }
}

#[allow(non_snake_case)]
pub const fn ast_expr_index_name_ast_expr_index_name(
    expr: ExprId,
    index: AstName,
    index_location: Location,
    op_position: Position,
    op: core::ffi::c_char,
) -> AstExprIndexName {
    AstExprIndexName::new(expr, index, index_location, op_position, op)
}
