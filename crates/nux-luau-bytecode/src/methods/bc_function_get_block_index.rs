use crate::records::bc_block::BcBlock;
use crate::records::bc_function::BcFunction;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BcFunction {
    pub fn get_block_index(&self, block: &BcBlock) -> u32 {
        let pos = self
            .blocks
            .iter()
            .position(|candidate| core::ptr::eq(candidate, block));
        LUAU_ASSERT!(pos.is_some());
        pos.unwrap_or(self.blocks.len()) as u32
    }
}
