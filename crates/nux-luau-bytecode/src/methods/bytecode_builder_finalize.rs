//! Node: `cxx:Method:Luau.Bytecode:Bytecode/src/BytecodeBuilder.cpp:676:finalize`
//!
//! Faithful port of `BytecodeBuilder::finalize`: assemble the final bytecode
//! blob — version byte, type-encoding version, string table, userdata type-name
//! mapping, then every function's pre-serialized `data` blob, then the main
//! function index. `bytecode` is taken out of `self` while writing so the
//! `&self` helpers (`write_string_table`) and `&mut self` field reads don't
//! alias the buffer being filled.

use crate::functions::write_byte::write_byte;
use crate::functions::write_var_int::write_var_int;
use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::string_ref::StringRef;
use nux_luau_common::enums::luau_bytecode_tag::{
    LBC_TYPE_VERSION_MAX, LBC_TYPE_VERSION_MIN, LBC_VERSION_CLASSES, LBC_VERSION_MAX,
    LBC_VERSION_MIN,
};
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BytecodeBuilder<'_> {
    pub fn finalize(&mut self) {
        LUAU_ASSERT!(self.bytecode.is_empty());

        let dump_code =
            (self.dump_flags & crate::enums::dump_flags::DumpFlags::Dump_Code as u32) != 0;
        for ut in &mut self.userdata_types {
            if ut.used {
                let bytes = ut.name.as_bytes();
                let hash = StringRef::hash_bytes(bytes);
                let new_index = (self.string_table.size() as u32).saturating_add(1);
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
                ut.nameRef = result.map_or(new_index, |(&mut idx, _)| idx);
            }
        }

        // preallocate space for bytecode blob
        let mut capacity: usize = 16;

        for (string_ref, _index) in self.string_table.iter() {
            capacity = capacity.saturating_add(string_ref.len()).saturating_add(2);
        }

        for func in &self.functions {
            capacity = capacity.saturating_add(func.data.len());
        }

        // assemble final bytecode blob — taken out of `self` so the buffer is
        // not aliased by the `&self`/field reads below.
        let mut bytecode = core::mem::take(&mut self.bytecode);
        bytecode.reserve(capacity);

        let version = self.get_version();
        LUAU_ASSERT!(
            (version >= LBC_VERSION_MIN.0 as u8 && version <= LBC_VERSION_MAX.0 as u8)
                || version == LBC_VERSION_CLASSES.0 as u8
        );

        bytecode.push(version);

        let typesversion = self.get_type_encoding_version();
        LUAU_ASSERT!(
            typesversion >= LBC_TYPE_VERSION_MIN.0 as u8
                && typesversion <= LBC_TYPE_VERSION_MAX.0 as u8
        );
        write_byte(&mut bytecode, typesversion);

        self.write_string_table(&mut bytecode);

        // Write the mapping between used type name indices and their name
        for (i, ut) in self.userdata_types.iter().enumerate() {
            if ut.used {
                write_byte(&mut bytecode, i.saturating_add(1) as u8);
                write_var_int(&mut bytecode, ut.nameRef as u64);
            }
        }

        // 0 marks the end of the mapping
        write_byte(&mut bytecode, 0);

        write_var_int(&mut bytecode, self.functions.len() as u64);

        for func in &self.functions {
            if nux_luau_common::FFlag::LuauBytecodeCostModel.get()
                || nux_luau_common::FFlag::LuauCompileEmitVectorDouble.get()
                || nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get()
            {
                write_var_int(&mut bytecode, func.data.len() as u64);
            }
            bytecode.extend_from_slice(&func.data);
        }

        LUAU_ASSERT!((self.main_function as usize) < self.functions.len());
        write_var_int(&mut bytecode, self.main_function as u64);

        self.bytecode = bytecode;
    }
}
