use crate::functions::write_var_int::writeVarInt;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::string_ref::StringRef;
use alloc::vec;
use alloc::vec::Vec;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder {
    pub(crate) fn write_string_table(&self, ss: &mut Vec<u8>) {
        let count = self.string_table.size();
        let mut strings: Vec<StringRef> = vec![
            StringRef {
                data: core::ptr::null(),
                length: 0,
            };
            count
        ];

        for (string_ref, &index) in self.string_table.iter() {
            LUAU_ASSERT!(index > 0 && (index as usize) <= strings.len());
            if let Some(slot) = strings.get_mut((index as usize).saturating_sub(1)) {
                *slot = *string_ref;
            }
        }

        writeVarInt(ss, strings.len() as u64);

        for s in strings {
            writeVarInt(ss, s.length as u64);
            let data = if s.length == 0 || s.data.is_null() {
                &[][..]
            } else {
                unsafe { core::slice::from_raw_parts(s.data as *const u8, s.length) }
            };
            ss.extend_from_slice(data);
        }
    }
}
