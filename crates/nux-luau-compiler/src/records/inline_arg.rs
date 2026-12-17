use crate::records::constant::Constant;
use crate::records::variable::VarInit;
use nux_luau_ast::arena::LocalId;

#[derive(Debug, Clone, Default)]
pub struct InlineArg {
    pub(crate) local: LocalId,
    pub(crate) reg: u8,
    pub(crate) value: Constant,
    pub(crate) allocpc: u32,
    pub(crate) init: VarInit,
}
