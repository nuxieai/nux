use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn validate_proto(&self, pid: i32) -> u8 {
        let Some(&func_id) = usize::try_from(pid).ok().and_then(|i| self.protos.get(i)) else {
            LUAU_ASSERT!(false);
            return 0;
        };
        let Some(func) = self.functions.get(func_id as usize) else {
            LUAU_ASSERT!(false);
            return 0;
        };
        func.numupvalues
    }
}
