use crate::arena::{FuncId, LocalId};
use crate::records::position::Position;

#[derive(Debug, Clone, Copy)]
pub struct AstStatLocalFunction {
    pub name: LocalId,
    pub func: FuncId,
    pub is_const: bool,
    /// Position of the `const` keyword; `Position::missing()` when `is_const` is false.
    pub const_keyword_begin: Position,
}
