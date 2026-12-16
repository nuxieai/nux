use crate::records::bc_inst::BcInst;
use crate::records::bc_inst_helper::BcInstHelper;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BcInstHelper<'_> {
    pub fn operator_deref(&self) -> &BcInst {
        LUAU_ASSERT!((self.op.index as usize) < self.graph.instructions.len());
        &self.graph.instructions[self.op.index as usize]
    }
}
