use crate::records::constant::Constant;
use nux_luau_ast::arena::ExprId;

#[derive(Debug, Clone, Default)]
pub struct ExprConstantChange {
    pub(crate) key: ExprId,
    pub(crate) old_value: Constant,
    pub(crate) was_absent: bool,
}
