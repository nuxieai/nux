use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn get_bytecode(&self) -> &[u8] {
        LUAU_ASSERT!(!self.bytecode.is_empty()); // did you forget to call finalize?
        &self.bytecode
    }
}
