use crate::arena::LocalId;
use crate::records::ast_expr_function::AstExprFunction;
use crate::records::position::Position;

#[derive(Debug, Clone, Copy)]
pub struct AstStatLocalFunction {
    pub name: LocalId,
    pub func: *mut AstExprFunction,
    pub is_const: bool,
    /// Position of the `const` keyword; `Position::missing()` when `is_const` is false.
    pub const_keyword_begin: Position,
}
