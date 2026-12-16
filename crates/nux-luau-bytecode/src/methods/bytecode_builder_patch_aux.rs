use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn patch_aux(&mut self, target_aux: usize, new_value: i32) {
        LUAU_ASSERT!(target_aux < self.insns.len());
        if let Some(slot) = self.insns.get_mut(target_aux) {
            *slot = new_value as u32;
        }
    }
}
