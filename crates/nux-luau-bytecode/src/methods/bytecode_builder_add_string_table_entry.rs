use crate::enums::dump_flags::DumpFlags;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::string_ref::StringRef;

impl BytecodeBuilder<'_> {
    pub fn add_string_table_entry(&mut self, value: StringRef) -> u32 {
        if let Some(idx) = self.string_table.find(&value) {
            return *idx;
        }

        let new_index = (self.string_table.size() as u32).saturating_add(1);
        if (self.dump_flags & DumpFlags::Dump_Code as u32) != 0 {
            self.debug_strings.push(value.clone());
        }
        self.string_table.try_insert(value, new_index);

        new_index
    }

    /// Look up `bytes` in the string table without allocating, only allocating
    /// an owned [`StringRef`] and inserting in a single probe on a miss.
    pub fn add_string_table_entry_bytes(&mut self, bytes: &[u8]) -> u32 {
        let hash = StringRef::hash_bytes(bytes);
        let new_index = (self.string_table.size() as u32).saturating_add(1);
        let dump_code = (self.dump_flags & DumpFlags::Dump_Code as u32) != 0;
        let mut inserted_key: Option<StringRef> = None;
        let result = self.string_table.find_or_insert_by(
            hash,
            |k| k.data.as_deref() == Some(bytes),
            || {
                let sref = StringRef::from_bytes(bytes);
                if dump_code {
                    inserted_key = Some(sref.clone());
                }
                sref
            },
            || new_index,
        );
        if let Some(key) = inserted_key {
            self.debug_strings.push(key);
        }
        result.map_or(new_index, |(&mut idx, _)| idx)
    }
}
