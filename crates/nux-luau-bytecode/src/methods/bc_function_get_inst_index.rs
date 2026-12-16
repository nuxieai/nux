use crate::records::bc_function::BcFunction;
use crate::records::bc_inst::BcInst;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BcFunction {
    pub fn get_inst_index(&self, inst: &BcInst) -> u32 {
        let pos = self
            .instructions
            .iter()
            .position(|candidate| core::ptr::eq(candidate, inst));
        LUAU_ASSERT!(pos.is_some());
        pos.unwrap_or(self.instructions.len()) as u32
    }
}
