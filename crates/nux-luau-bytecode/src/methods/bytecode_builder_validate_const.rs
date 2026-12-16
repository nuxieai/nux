use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn validate_const(&self, cid: i32) {
        LUAU_ASSERT!((cid as usize) < self.constants.len());
    }
}
