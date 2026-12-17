use crate::arena::LocalId;

#[derive(Debug, Clone, Copy, Default)]
pub struct Local {
    pub local: LocalId,
    pub offset: u32,
}
