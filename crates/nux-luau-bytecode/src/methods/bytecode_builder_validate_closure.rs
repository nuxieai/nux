use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn validate_closure(&self, cid: i32) -> u8 {
        let Some(c) = usize::try_from(cid)
            .ok()
            .and_then(|i| self.constants.get(i))
        else {
            LUAU_ASSERT!(false);
            return 0;
        };
        let proto = c.value.as_closure();
        let Some(func) = self.functions.get(proto as usize) else {
            LUAU_ASSERT!(false);
            return 0;
        };
        func.numupvalues
    }
}
