use crate::records::constant::Constant;
use nux_luau_ast::arena::LocalId;

#[derive(Debug, Clone)]
pub struct LocalConstantChange {
    pub(crate) key: LocalId,
    pub(crate) old_value: Constant,
    pub(crate) was_absent: bool,
}

impl Default for LocalConstantChange {
    fn default() -> Self {
        Self {
            key: LocalId::NONE,
            old_value: Constant::default(),
            was_absent: false,
        }
    }
}
