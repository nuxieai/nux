use crate::functions::write_var_int::writeVarInt;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::string_ref::StringRef;
use alloc::vec;
use alloc::vec::Vec;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub(crate) fn write_string_table(&self, ss: &mut Vec<u8>) {
        let count = self.string_table.size();
        let mut strings: Vec<StringRef> = vec![StringRef::default(); count];

        for (string_ref, &index) in self.string_table.iter() {
            LUAU_ASSERT!(index > 0 && (index as usize) <= strings.len());
            if let Some(slot) = strings.get_mut((index as usize).saturating_sub(1)) {
                *slot = string_ref.clone();
            }
        }

        writeVarInt(ss, strings.len() as u64);

        for s in strings {
            let data = s.as_bytes();
            writeVarInt(ss, data.len() as u64);
            ss.extend_from_slice(data);
        }
    }
}
