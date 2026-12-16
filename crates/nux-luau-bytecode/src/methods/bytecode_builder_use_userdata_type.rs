use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn use_userdata_type(&mut self, index: u32) {
        LUAU_ASSERT!((index as usize) < self.userdata_types.len());
        if let Some(ty) = self.userdata_types.get_mut(index as usize) {
            ty.used = true;
        }
    }
}
