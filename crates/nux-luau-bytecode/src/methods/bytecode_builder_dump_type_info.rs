use crate::functions::get_base_type_string::get_base_type_string;
use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::string::String;
use nux_luau_common::enums::luau_bytecode_type::LBC_TYPE_FUNCTION;
use nux_luau_common::functions::format_append::formatAppend;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn dump_type_info(&self) -> String {
        let mut result = String::new();

        const LBC_TYPE_OPTIONAL_BIT: u8 = 0x80;

        for (i, function) in self.functions.iter().enumerate() {
            let typeinfo = function.typeinfo.as_slice();
            let Some(&encoded_type) = typeinfo.first() else {
                continue;
            };

            LUAU_ASSERT!(encoded_type == LBC_TYPE_FUNCTION.0 as u8);

            formatAppend(&mut result, format_args!("{}: function(", i));

            LUAU_ASSERT!(typeinfo.len() >= 2);

            let numparams = typeinfo.get(1).copied().unwrap_or(0);

            LUAU_ASSERT!(numparams as usize <= typeinfo.len().saturating_sub(2));

            for (j, &et) in typeinfo.iter().skip(2).take(numparams as usize).enumerate() {
                let optional = if (et & LBC_TYPE_OPTIONAL_BIT) != 0 {
                    "?"
                } else {
                    ""
                };

                let base_type_str = get_base_type_string(et);
                formatAppend(&mut result, format_args!("{}{}", base_type_str, optional));

                if j.saturating_add(1) != numparams as usize {
                    formatAppend(&mut result, format_args!(", "));
                }
            }

            formatAppend(&mut result, format_args!(")\n"));
        }

        result
    }
}
