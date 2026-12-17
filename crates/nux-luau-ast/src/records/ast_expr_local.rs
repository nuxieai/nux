use crate::arena::LocalId;

#[derive(Debug, Clone, Copy)]
pub struct AstExprLocal {
    pub local: LocalId,
    pub upvalue: bool,
}
