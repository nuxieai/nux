use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder {
    pub fn validate_closure(&self, cid: i32) -> u8 {
        let proto = self.constants[cid as usize].value.as_closure();
        LUAU_ASSERT!(proto < self.functions.len() as u32);
        self.functions[proto as usize].numupvalues
    }
}
