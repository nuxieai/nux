use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::string::String;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn dump_function(&self, id: u32) -> String {
        LUAU_ASSERT!(id < self.functions.len() as u32);
        self.functions
            .get(id as usize)
            .map(|f| f.dump.clone())
            .unwrap_or_default()
    }
}
