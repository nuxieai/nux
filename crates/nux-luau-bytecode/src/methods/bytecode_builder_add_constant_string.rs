use crate::enums::r#type::Type;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::constant::Constant;
use crate::records::constant::ConstantValue;
use crate::records::constant_key::ConstantKey;
use crate::records::string_ref::StringRef;

impl BytecodeBuilder<'_> {
    pub fn add_constant_string(&mut self, value: StringRef) -> i32 {
        let index = self.add_string_table_entry(value);
        self.add_constant_string_index(index)
    }

    /// Add a string constant from borrowed bytes, avoiding allocation when
    /// `bytes` is already present in the string table.
    pub fn add_constant_string_bytes(&mut self, bytes: &[u8]) -> i32 {
        let index = self.add_string_table_entry_bytes(bytes);
        self.add_constant_string_index(index)
    }

    fn add_constant_string_index(&mut self, index: u32) -> i32 {
        let c = Constant {
            r#type: Type::Type_String,
            value: ConstantValue::String(index),
        };

        let k = ConstantKey {
            r#type: Type::Type_String,
            value: index as u64,
            extra1: 0,
            extra2: 0,
            extra3: 0,
        };

        self.add_constant(k, c)
    }
}
