use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::vec;
use alloc::vec::Vec;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder {
    pub fn get_string_table(&self) -> Vec<&[u8]> {
        let table_len = self.string_table.size();
        let mut strings: Vec<&[u8]> = vec![&[][..]; table_len];

        for (string_ref, &index) in self.string_table.iter() {
            LUAU_ASSERT!(index > 0 && (index as usize) <= strings.len());
            let data = if string_ref.length == 0 || string_ref.data.is_null() {
                &[][..]
            } else {
                unsafe {
                    core::slice::from_raw_parts(string_ref.data as *const u8, string_ref.length)
                }
            };
            if let Some(slot) = strings.get_mut((index as usize).saturating_sub(1)) {
                *slot = data;
            }
        }
        strings
    }
}
