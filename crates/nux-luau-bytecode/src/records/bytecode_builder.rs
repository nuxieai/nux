use crate::enums::dump_flags::DumpFlags;
use crate::enums::r#type::Type;
use crate::records::bytecode_encoder::BytecodeEncoder;
use crate::records::class_shape::ClassShape;
use crate::records::constant::Constant;
use crate::records::constant_key::ConstantKey;
use crate::records::constant_key_hash::ConstantKeyHash;
use crate::records::debug_local_bytecode_builder::DebugLocal;
use crate::records::debug_upval::DebugUpval;
use crate::records::function::Function;
use crate::records::jump::Jump;
use crate::records::string_ref::StringRef;
use crate::records::string_ref_hash::StringRefHash;
use crate::records::table_shape::TableShape;
use crate::records::table_shape_hash::TableShapeHash;
use crate::records::typed_local_bytecode_builder::TypedLocal;
use crate::records::typed_upval::TypedUpval;
use crate::records::userdata_type::UserdataType;
use nux_luau_common::records::dense_hash_map::DenseHashMap;
use nux_luau_common::records::dense_hash_table::DenseEqDefault;
use nux_luau_common::type_aliases::dense_hash_default::DenseHashDefault;

pub struct BytecodeBuilder<'enc> {
    pub(crate) functions: Vec<Function>,
    pub(crate) current_function: u32,
    pub(crate) main_function: u32,

    pub(crate) total_instruction_count: usize,
    pub(crate) insns: Vec<u32>,
    pub(crate) lines: Vec<i32>,
    pub(crate) constants: Vec<Constant>,
    pub(crate) protos: Vec<u32>,
    pub(crate) jumps: Vec<Jump>,

    pub(crate) table_shapes: Vec<TableShape>,
    pub(crate) class_shapes: Vec<ClassShape>,

    pub(crate) fb_slots: Vec<u32>,

    pub(crate) has_long_jumps: bool,
    pub(crate) jump_overflow: bool,

    pub(crate) constant_map:
        DenseHashMap<ConstantKey, i32, DenseHashDefault<ConstantKey>, DenseEqDefault<ConstantKey>>,
    pub(crate) table_shape_map:
        DenseHashMap<TableShape, i32, DenseHashDefault<TableShape>, DenseEqDefault<TableShape>>,
    pub(crate) proto_map: DenseHashMap<u32, i16>,

    pub(crate) debug_line: i32,

    pub(crate) debug_locals: Vec<DebugLocal>,
    pub(crate) debug_upvals: Vec<DebugUpval>,

    pub(crate) typed_locals: Vec<TypedLocal>,
    pub(crate) typed_upvals: Vec<TypedUpval>,

    pub(crate) userdata_types: Vec<UserdataType>,

    pub(crate) string_table:
        DenseHashMap<StringRef, u32, DenseHashDefault<StringRef>, DenseEqDefault<StringRef>>,
    pub(crate) debug_strings: Vec<StringRef>,
    pub(crate) owned_strings: alloc::collections::BTreeSet<alloc::sync::Arc<[u8]>>,
    pub(crate) function_string_count: usize,
    pub(crate) function_debug_strings_len: usize,
    pub(crate) function_dump_remarks_len: usize,
    pub(crate) pending_owned_strings: Vec<alloc::sync::Arc<[u8]>>,

    pub(crate) debug_remarks: Vec<(u32, u32)>,
    pub(crate) debug_remark_buffer: String,

    pub(crate) encoder: Option<&'enc mut dyn BytecodeEncoder>,
    pub(crate) bytecode: Vec<u8>,

    pub(crate) dump_flags: u32,
    pub(crate) dump_source: Vec<String>,
    pub(crate) dump_remarks: Vec<(i32, String)>,

    pub(crate) temp_type_info: Vec<u8>,

    pub(crate) dump_function_ptr: Option<fn(&BytecodeBuilder<'_>, &mut Vec<i32>) -> String>,
}

impl core::fmt::Debug for BytecodeBuilder<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BytecodeBuilder")
            .field("functions", &self.functions.len())
            .field("current_function", &self.current_function)
            .field("main_function", &self.main_function)
            .field("has_encoder", &self.encoder.is_some())
            .finish()
    }
}

/// Snapshot of chunk-level [`BytecodeBuilder`] state used to roll back a
/// failed compilation cleanly so the caller can reuse the builder.
#[derive(Debug, Clone)]
pub struct BytecodeBuilderCheckpoint {
    functions_len: usize,
    current_function: u32,
    main_function: u32,
    total_instruction_count: usize,
    userdata_types: Vec<UserdataType>,
    string_table_size: usize,
    debug_strings_len: usize,
    dump_remarks_len: usize,
    bytecode_len: usize,
    owned_strings: alloc::collections::BTreeSet<alloc::sync::Arc<[u8]>>,
    function_string_count: usize,
    function_debug_strings_len: usize,
    function_dump_remarks_len: usize,
}

impl BytecodeBuilder<'_> {
    pub fn get_string_hash(key: &StringRef) -> u32 {
        crate::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash(key)
    }

    /// Capture a checkpoint of the builder before starting a compilation unit.
    pub fn checkpoint(&self) -> BytecodeBuilderCheckpoint {
        BytecodeBuilderCheckpoint {
            functions_len: self.functions.len(),
            current_function: self.current_function,
            main_function: self.main_function,
            total_instruction_count: self.total_instruction_count,
            userdata_types: self.userdata_types.clone(),
            string_table_size: self.string_table.size(),
            debug_strings_len: self.debug_strings.len(),
            dump_remarks_len: self.dump_remarks.len(),
            bytecode_len: self.bytecode.len(),
            owned_strings: self.owned_strings.clone(),
            function_string_count: self.function_string_count,
            function_debug_strings_len: self.function_debug_strings_len,
            function_dump_remarks_len: self.function_dump_remarks_len,
        }
    }

    /// Restore the builder to `checkpoint`, discarding any open or committed
    /// prototypes, strings, userdata types, and per-function scratch buffers
    /// accumulated since the checkpoint was taken.
    pub fn rollback(&mut self, checkpoint: BytecodeBuilderCheckpoint) {
        self.functions.truncate(checkpoint.functions_len);
        self.current_function = checkpoint.current_function;
        self.main_function = checkpoint.main_function;
        self.total_instruction_count = checkpoint.total_instruction_count;
        self.userdata_types = checkpoint.userdata_types;
        self.debug_strings.truncate(checkpoint.debug_strings_len);
        self.dump_remarks.truncate(checkpoint.dump_remarks_len);
        self.bytecode.truncate(checkpoint.bytecode_len);
        if self.string_table.size() > checkpoint.string_table_size {
            if checkpoint.string_table_size == 0 {
                self.string_table.clear();
            } else {
                let kept: Vec<(StringRef, u32)> = self
                    .string_table
                    .iter()
                    .filter(|(_, idx)| (**idx as usize) <= checkpoint.string_table_size)
                    .map(|(key, &idx)| (key.clone(), idx))
                    .collect();
                self.string_table.clear();
                for (key, idx) in kept {
                    self.string_table.try_insert(key, idx);
                }
            }
        }
        self.owned_strings = checkpoint.owned_strings;
        self.function_string_count = checkpoint.function_string_count;
        self.function_debug_strings_len = checkpoint.function_debug_strings_len;
        self.function_dump_remarks_len = checkpoint.function_dump_remarks_len;
        self.pending_owned_strings.clear();
        self.has_long_jumps = false;
        self.jump_overflow = false;
        self.debug_line = 0;
        self.class_shapes.clear();
        self.temp_type_info.clear();
        self.clear_state();
    }

    /// Copy `bytes` into deduplicated builder-owned storage and return a
    /// [`StringRef`] sharing that buffer.
    pub(crate) fn intern_owned_bytes(&mut self, bytes: &[u8]) -> StringRef {
        if bytes.is_empty() {
            return StringRef::from_bytes(&[]);
        }
        if let Some(existing) = self.owned_strings.get(bytes) {
            return StringRef::from_arc(alloc::sync::Arc::clone(existing));
        }
        let owned: alloc::sync::Arc<[u8]> = alloc::sync::Arc::from(bytes);
        let sref = StringRef::from_arc(alloc::sync::Arc::clone(&owned));
        if self.current_function != u32::MAX {
            self.pending_owned_strings
                .push(alloc::sync::Arc::clone(&owned));
        }
        self.owned_strings.insert(owned);
        sref
    }

    /// Retain a shared `Arc<[u8]>` in deduplicated builder-owned storage without
    /// copying its bytes and return a [`StringRef`].
    pub(crate) fn intern_owned_arc(&mut self, bytes: &alloc::sync::Arc<[u8]>) -> StringRef {
        if bytes.is_empty() {
            return StringRef::from_bytes(&[]);
        }
        if let Some(existing) = self.owned_strings.get(bytes.as_ref()) {
            return StringRef::from_arc(alloc::sync::Arc::clone(existing));
        }
        let owned = alloc::sync::Arc::clone(bytes);
        let sref = StringRef::from_arc(alloc::sync::Arc::clone(&owned));
        if self.current_function != u32::MAX {
            self.pending_owned_strings
                .push(alloc::sync::Arc::clone(&owned));
        }
        self.owned_strings.insert(owned);
        sref
    }

    /// Encode a signed 24-bit `E` operand for `LOP_JUMPX`, returning `None`
    /// when `offset` falls outside `[-2^23, 2^23 - 1]`.
    #[inline]
    pub(crate) fn encode_jumpx_offset(offset: i32) -> Option<u32> {
        const MIN_E: i32 = -(1 << 23);
        const MAX_E: i32 = (1 << 23) - 1;
        if !(MIN_E..=MAX_E).contains(&offset) {
            return None;
        }
        Some(((offset as u32) & 0x00ff_ffff) << 8)
    }

    #[inline]
    pub(crate) fn has_jump_overflow(&self) -> bool {
        self.jump_overflow
    }

    /// Discard the currently open function without committing a prototype into `self.functions`
    /// and restore chunk-level string state to before `begin_function`.
    pub(crate) fn abort_function(&mut self) {
        if self.current_function == u32::MAX {
            return;
        }
        let current = self.current_function as usize;
        if current.checked_add(1) == Some(self.functions.len()) {
            self.functions.pop();
        }
        self.debug_strings.truncate(self.function_debug_strings_len);
        self.dump_remarks.truncate(self.function_dump_remarks_len);
        if self.string_table.size() > self.function_string_count {
            let kept: Vec<(StringRef, u32)> = self
                .string_table
                .iter()
                .filter(|(_, idx)| (**idx as usize) <= self.function_string_count)
                .map(|(key, &idx)| (key.clone(), idx))
                .collect();
            self.string_table.clear();
            for (key, idx) in kept {
                self.string_table.try_insert(key, idx);
            }
        }
        for owned in self.pending_owned_strings.drain(..) {
            self.owned_strings.remove(&owned);
        }
        self.current_function = u32::MAX;
        self.has_long_jumps = false;
        self.jump_overflow = false;
        self.debug_line = 0;
        self.class_shapes.clear();
        self.temp_type_info.clear();
        self.clear_state();
    }

    /// Patch the signed 24-bit `E` target offset of an emitted `LOP_JUMPX` instruction.
    pub(crate) fn patch_jump_e(&mut self, jump_label: usize, target_label: usize) -> bool {
        let insns_len = self.insns.len();
        if target_label >= insns_len {
            self.jump_overflow = true;
            return false;
        }
        let Some(insn) = self.insns.get_mut(jump_label) else {
            self.jump_overflow = true;
            return false;
        };
        if (*insn & 0xff) != (nux_luau_common::enums::luau_opcode::LuauOpcode::LOP_JUMPX as u32) {
            self.jump_overflow = true;
            return false;
        }
        let Ok(target_i32) = i32::try_from(target_label) else {
            self.jump_overflow = true;
            return false;
        };
        let Ok(jump_i32) = i32::try_from(jump_label) else {
            self.jump_overflow = true;
            return false;
        };
        let Some(encoded) = target_i32
            .checked_sub(jump_i32)
            .and_then(|diff| diff.checked_sub(1))
            .and_then(Self::encode_jumpx_offset)
        else {
            self.jump_overflow = true;
            return false;
        };
        *insn = (*insn & 0xff) | encoded;
        true
    }

    pub const DUMP_CODE: u32 = DumpFlags::Dump_Code as u32;
    pub const DUMP_LINES: u32 = DumpFlags::Dump_Lines as u32;
    pub const DUMP_SOURCE: u32 = DumpFlags::Dump_Source as u32;
    pub const DUMP_LOCALS: u32 = DumpFlags::Dump_Locals as u32;
    pub const DUMP_REMARKS: u32 = DumpFlags::Dump_Remarks as u32;
    pub const DUMP_TYPES: u32 = DumpFlags::Dump_Types as u32;
    pub const DUMP_CONSTANTS: u32 = DumpFlags::Dump_Constants as u32;
}

struct DummyEncoder;

impl BytecodeEncoder for DummyEncoder {
    fn encode(&mut self, _data: &mut [u32]) {}
}

impl Default for ConstantKey {
    fn default() -> Self {
        Self {
            r#type: Type::Type_Nil,
            value: 0,
            extra1: 0,
            extra2: 0,
            extra3: 0,
        }
    }
}

impl Default for BytecodeBuilder<'_> {
    fn default() -> Self {
        Self {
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
            constant_map: DenseHashMap::new(ConstantKey {
                r#type: Type::Type_Nil,
                value: 0,
                extra1: 0,
                extra2: 0,
                extra3: 0,
            }),
            table_shape_map: DenseHashMap::new(TableShape {
                keys: [0; 32],
                constants: [-1; 32],
                length: 0,
                hasConstants: false,
            }),
            proto_map: DenseHashMap::new(!0u32),
            debug_line: 0,
            debug_locals: Vec::new(),
            debug_upvals: Vec::new(),
            typed_locals: Vec::new(),
            typed_upvals: Vec::new(),
            userdata_types: Vec::new(),
            string_table: DenseHashMap::new(StringRef::default()),
            debug_strings: Vec::new(),
            owned_strings: alloc::collections::BTreeSet::new(),
            function_string_count: 0,
            function_debug_strings_len: 0,
            function_dump_remarks_len: 0,
            pending_owned_strings: Vec::new(),
            debug_remarks: Vec::new(),
            debug_remark_buffer: String::new(),
            encoder: None,
            bytecode: Vec::new(),
            dump_flags: 0,
            dump_source: Vec::new(),
            dump_remarks: Vec::new(),
            temp_type_info: Vec::new(),
            dump_function_ptr: None,
        }
    }
}
