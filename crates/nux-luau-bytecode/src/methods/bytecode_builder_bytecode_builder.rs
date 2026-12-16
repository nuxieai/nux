use crate::records::bytecode_builder::BytecodeBuilder;
use crate::records::bytecode_encoder::BytecodeEncoder;
use crate::records::constant_key::ConstantKey;
use crate::records::string_ref::StringRef;
use crate::records::table_shape::TableShape;
use alloc::string::String;
use alloc::vec::Vec;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

impl<'enc> BytecodeBuilder<'enc> {
    pub fn new(encoder: Option<&'enc mut dyn BytecodeEncoder>) -> Self {
        let constant_map = DenseHashMap::new(ConstantKey {
            r#type: crate::enums::r#type::Type::Type_Nil,
            value: !0u64,
            extra1: 0,
            extra2: 0,
            extra3: 0,
        });

        let table_shape_map = DenseHashMap::new(TableShape::default());

        let proto_map = DenseHashMap::new(!0u32);

        let string_table = DenseHashMap::new(StringRef::default());

        let mut result = BytecodeBuilder {
            functions: Vec::new(),
            current_function: !0u32,
            main_function: !0u32,
            total_instruction_count: 0,
            insns: Vec::new(),
            lines: Vec::new(),
            constants: Vec::new(),
            protos: Vec::new(),
            jumps: Vec::new(),
            table_shapes: Vec::new(),
            class_shapes: Vec::new(),
            fb_slots: Vec::new(),
            has_long_jumps: false,
            jump_overflow: false,
            constant_map,
            table_shape_map,
            proto_map,
            debug_line: 0,
            debug_locals: Vec::new(),
            debug_upvals: Vec::new(),
            typed_locals: Vec::new(),
            typed_upvals: Vec::new(),
            userdata_types: Vec::new(),
            string_table,
            debug_strings: Vec::new(),
            owned_strings: alloc::collections::BTreeSet::new(),
            function_string_count: 0,
            function_debug_strings_len: 0,
            function_dump_remarks_len: 0,
            pending_owned_strings: Vec::new(),
            debug_remarks: Vec::new(),
            debug_remark_buffer: String::new(),
            encoder,
            bytecode: Vec::new(),
            dump_flags: 0,
            dump_source: Vec::new(),
            dump_remarks: Vec::new(),
            temp_type_info: Vec::new(),
            dump_function_ptr: None,
        };

        result.insns.reserve(32);
        result.lines.reserve(32);
        result.constants.reserve(16);
        result.protos.reserve(16);
        result.functions.reserve(8);

        let empty_key = StringRef::from_bytes(&[]);
        LUAU_ASSERT!(result.string_table.find(&empty_key).is_none());

        result
    }
}
